#!/bin/bash
# Usage: audit.sh WORK_DIR
#
# Scans the SBOMs and the Docker images of the latest release. Writes `title.txt` and `report.md` in
# WORK_DIR, and `advisories` when there are security advisories. Exits with non-zero only on errors.
set -euo pipefail

WORK=$(mkdir -p "$1" && cd "$1" && pwd)
TOOLS=$(dirname "$(readlink -f "$0")")
OWNER=woofdogtw

audit() {
    python3 -I "$TOOLS/audit.py" "$@"
}

cd "$WORK"
: > findings.jsonl
REPO=sylvia-iot-core
TAG=$(gh release view -R "$OWNER/$REPO" --json tagName -q .tagName)
mkdir -p sbom
gh release download "$TAG" -R "$OWNER/$REPO" -p sbom.tar.xz -D sbom --clobber
tar xJf sbom/sbom.tar.xz -C sbom
# rumqttd is for demonstrations only.
audit sbom sbom --exclude rumqttd >> findings.jsonl
for BIN in auth broker coremgr data core; do
    trivy image -q --scanners vuln --pkg-types os --ignore-unfixed --format json -o trivy.json \
        "ghcr.io/$OWNER/sylvia-iot-$BIN:${TAG#v}-alpine"
    audit trivy trivy.json >> findings.jsonl
done

echo "Security advisories in $REPO $TAG" > title.txt
rm -f advisories
CODE=0
audit report findings.jsonl --title "$REPO $TAG" --ignore "$TOOLS/ignore.toml" > report.md || CODE=$?
cat report.md
if [ $CODE -eq 3 ]; then
    touch advisories
elif [ $CODE -ne 0 ]; then
    exit $CODE
fi
