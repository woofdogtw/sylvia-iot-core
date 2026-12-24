#!/usr/bin/env python3
"""Collects security advisories from scanners and writes the audit report.

Collectors print findings as JSON lines:

    audit.py sbom DIR [--exclude NAME]...   Scans CycloneDX SBOMs in DIR with osv-scanner. Packages
                                            reachable only through the excluded packages are skipped.
    audit.py trivy FILE                     Reads the output of `trivy --format json`.

The report merges the findings, applies the ignore list and prints Markdown. It exits with 3 when
there are advisories that are not warnings or ignored, so that errors (exit code 1) differ:

    audit.py report FILE --title TITLE [--ignore FILE]
"""

import argparse
import datetime
import json
import os
import shutil
import subprocess
import sys
import tempfile
import tomllib

ADVISORIES = 3
SEVERITIES = ["critical", "high", "medium", "moderate", "low", "info", "unknown"]


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("sbom")
    p.add_argument("dir")
    p.add_argument("--exclude", action="append", default=[])
    sub.add_parser("trivy").add_argument("file")
    p = sub.add_parser("report")
    p.add_argument("file")
    p.add_argument("--title", required=True)
    p.add_argument("--ignore")
    args = parser.parse_args()

    if args.command == "report":
        sys.exit(report(args.file, args.title, args.ignore))
    if args.command == "sbom":
        findings = scan_sboms(args.dir, set(args.exclude))
    else:
        with open(args.file) as f:
            findings = read_trivy(f.read())
    for finding in findings:
        print(json.dumps(finding))


def finding(id, aliases, package, version, severity, summary, fixed, url, warning=False):
    """Returns a normalized finding."""
    return {
        "id": id,
        "aliases": sorted(set(aliases) - {id}),
        "package": package,
        "version": version,
        "severity": severity or "unknown",
        "summary": summary or "",
        "fixed": fixed or "",
        "url": url,
        "warning": warning,
    }


def advisory_url(id):
    """Returns the page of the advisory ID."""
    if id.startswith("RUSTSEC-"):
        return f"https://rustsec.org/advisories/{id}"
    if id.startswith("GHSA-"):
        return f"https://github.com/advisories/{id}"
    return f"https://osv.dev/vulnerability/{id}"


def cvss_severity(score):
    """Returns the severity of the CVSS base score."""
    try:
        score = float(score)
    except (TypeError, ValueError):
        return "unknown"
    if score >= 9.0:
        return "critical"
    if score >= 7.0:
        return "high"
    if score >= 4.0:
        return "medium"
    return "low" if score > 0 else "unknown"


def cyclonedx_files(dir):
    """Returns paths and contents of CycloneDX JSON files under the directory."""
    for root, _, files in os.walk(dir):
        for name in sorted(files):
            if not name.endswith(".json"):
                continue
            path = os.path.join(root, name)
            try:
                with open(path) as f:
                    bom = json.load(f)
            except (OSError, ValueError):
                continue
            if isinstance(bom, dict) and bom.get("bomFormat") == "CycloneDX":
                yield path, bom


def reachable(bom, excludes):
    """Returns `(name, version)` of components reachable from the root without passing through the
    excluded names, or `None` to keep all components when there is no dependency graph."""
    components = {}

    def add(items):
        for c in items or []:
            if c.get("bom-ref"):
                components[c["bom-ref"]] = (c.get("name"), c.get("version"))
            add(c.get("components"))

    root = (bom.get("metadata") or {}).get("component")
    add([root] if root else [])
    add(bom.get("components"))
    graph = {d["ref"]: d.get("dependsOn") or [] for d in bom.get("dependencies") or []}
    if not graph:
        return None
    if root and root.get("bom-ref") in graph:
        roots = [root["bom-ref"]]
    else:
        # Some generators do not describe the root component, so use nodes without dependents.
        children = {c for deps in graph.values() for c in deps}
        roots = [ref for ref in graph if ref not in children]
    seen = set()
    stack = [ref for ref in roots if components.get(ref, (None,))[0] not in excludes]
    while stack:
        ref = stack.pop()
        if ref in seen:
            continue
        seen.add(ref)
        for child in graph.get(ref, []):
            if child not in seen and components.get(child, (None,))[0] not in excludes:
                stack.append(child)
    return {components[ref] for ref in seen if ref in components}


def scan_sboms(dir, excludes):
    """Scans CycloneDX SBOMs with osv-scanner."""
    findings = []
    count = 0
    for path, bom in cyclonedx_files(dir):
        count += 1
        keep = reachable(bom, excludes) if excludes else None
        if excludes and keep is None:
            print(f"{path}: no dependency graph, nothing is excluded", file=sys.stderr)
        for package, vulns, groups in osv_scan(path):
            if keep is not None and (package["name"], package["version"]) not in keep:
                continue
            by_id = {v["id"]: v for v in vulns}
            for group in groups:
                items = [by_id[id] for id in group["ids"] if id in by_id]
                if not items:
                    continue
                ids = group["ids"]
                id = next((i for i in ids if i.startswith("RUSTSEC-")), ids[0])
                informational = any(
                    (a.get("database_specific") or {}).get("informational")
                    for v in items
                    for a in v.get("affected") or []
                )
                fixed = sorted(
                    {
                        e["fixed"]
                        for v in items
                        for a in v.get("affected") or []
                        if (a.get("package") or {}).get("name", package["name"]) == package["name"]
                        for r in a.get("ranges") or []
                        for e in r.get("events") or []
                        if "fixed" in e
                    }
                )
                findings.append(
                    finding(
                        id,
                        set(ids) | set(group.get("aliases") or []),
                        package["name"],
                        package["version"],
                        cvss_severity(group.get("max_severity")),
                        next((v.get("summary") for v in items if v.get("summary")), ""),
                        ", ".join(fixed),
                        advisory_url(id),
                        warning=bool(informational),
                    )
                )
    if count == 0:
        raise SystemExit(f"no CycloneDX SBOM in {dir}")
    return findings


def osv_scan(path):
    """Runs osv-scanner and returns packages with vulnerabilities and groups."""
    scanner = os.environ.get("OSV_SCANNER") or shutil.which("osv-scanner")
    if not scanner:
        raise SystemExit("osv-scanner is not found")
    with tempfile.TemporaryDirectory() as tmp:
        # osv-scanner detects SBOMs by file names.
        sbom = os.path.join(tmp, "sbom.cdx.json")
        shutil.copyfile(path, sbom)
        result = subprocess.run(
            [scanner, "scan", "source", "--format", "json", "-L", sbom],
            capture_output=True,
            text=True,
        )
    # 0: no vulnerabilities, 1: vulnerabilities found, 128: no packages found.
    if result.returncode not in (0, 1, 128):
        raise SystemExit(f"osv-scanner {path} error {result.returncode}: {result.stderr}")
    if result.returncode == 128:
        return []
    output = json.loads(result.stdout or "{}")
    return [
        (p["package"], p.get("vulnerabilities") or [], p.get("groups") or [])
        for r in output.get("results") or []
        for p in r.get("packages") or []
    ]


def read_trivy(content):
    """Reads advisories of `trivy --format json`."""
    data = json.loads(content)
    # Packages built from the same source, such as busybox and ssl_client, share advisories.
    groups = {}
    for result in data.get("Results") or []:
        for v in result.get("Vulnerabilities") or []:
            key = (v["VulnerabilityID"], v.get("InstalledVersion"), v.get("FixedVersion"))
            groups.setdefault(key, (v, []))[1].append(v.get("PkgName"))
    findings = []
    for (id, version, fixed), (v, packages) in groups.items():
        findings.append(
            finding(
                id,
                [],
                ", ".join(sorted(set(packages))),
                version,
                (v.get("Severity") or "unknown").lower(),
                v.get("Title"),
                fixed,
                v.get("PrimaryURL") or advisory_url(id),
            )
        )
    return findings


def load_ignores(path):
    """Returns ignored IDs that are not expired, with their reasons and dates."""
    if not path:
        return {}
    with open(path, "rb") as f:
        data = tomllib.load(f)
    today = datetime.date.today()
    ignores = {}
    for item in data.get("ignore") or []:
        until = item["until"]
        if isinstance(until, datetime.datetime):
            until = until.date()
        if today <= until:
            ignores[item["id"]] = (item.get("reason", ""), until)
    return ignores


def merge(findings):
    """Merges findings of the same package and version with common IDs."""
    merged = []
    for f in findings:
        ids = {f["id"], *f["aliases"]}
        for m in merged:
            if (m["package"], m["version"]) == (f["package"], f["version"]) and ids & {
                m["id"],
                *m["aliases"],
            }:
                m["aliases"] = sorted((set(m["aliases"]) | ids) - {m["id"]})
                if SEVERITIES.index(f["severity"]) < SEVERITIES.index(m["severity"]):
                    m["severity"] = f["severity"]
                m["warning"] = m["warning"] and f["warning"]
                break
        else:
            merged.append(dict(f))
    return merged


def cell(text):
    """Escapes text for a Markdown table cell."""
    return str(text or "-").replace("|", "\\|").replace("\n", " ")


def report(path, title, ignore_path):
    """Prints the Markdown report. Returns `ADVISORIES` when there are advisories."""
    with open(path) as f:
        findings = merge(json.loads(line) for line in f if line.strip())
    ignores = load_ignores(ignore_path)
    advisories, warnings, ignored = [], [], []
    for f in findings:
        hit = next((i for i in (f["id"], *f["aliases"]) if i in ignores), None)
        if hit:
            ignored.append((f, hit))
        elif f["warning"]:
            warnings.append(f)
        else:
            advisories.append(f)
    advisories.sort(key=lambda f: (SEVERITIES.index(f["severity"]), f["package"], f["id"]))

    if advisories:
        print(f"{title} depends on packages with security advisories:")
        print()
        print("| Advisory | Package | Version | Severity | Fixed in | Summary |")
        print("| -------- | ------- | ------- | -------- | -------- | ------- |")
        for f in advisories:
            print(
                f"| [{f['id']}]({f['url']}) | {cell(f['package'])} | {cell(f['version'])} "
                f"| {f['severity']} | {cell(f['fixed'])} | {cell(f['summary'])} |"
            )
        print()
        print(
            "Update the dependencies and release a new version. If an advisory does not affect"
            " this project, add it to `.github/workflows/files/audit/ignore.toml` with the reason"
            " and the expiration date."
        )
    else:
        print(f"No security advisories in {title}.")
    if warnings:
        print()
        print("Warnings:")
        print()
        for f in warnings:
            print(f"- [{f['id']}]({f['url']}) {f['package']} {f['version']}: {f['summary']}")
    if ignored:
        print()
        print("Ignored:")
        print()
        for f, hit in ignored:
            reason, until = ignores[hit]
            print(f"- {hit} {f['package']} {f['version']} until {until}: {reason}")
    return ADVISORIES if advisories else 0


if __name__ == "__main__":
    main()
