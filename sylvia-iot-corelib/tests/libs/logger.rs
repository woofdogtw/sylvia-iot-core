use std::{
    io::Write,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    body::Body,
    extract::{ConnectInfo, Request},
    http::StatusCode,
    routing,
};
use axum_test::TestServer;
use clap::Command;
use laboratory::{SpecContext, expect};
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::trace::SdkTracerProvider;
use serde_json::{Map, Value};
use tokio::runtime::{Builder, Runtime};
use tower::Service;
use tracing::{info, info_span, warn};
use tracing_log::log::{self, Level, Record};
use tracing_subscriber::{EnvFilter, Registry, fmt::MakeWriter, layer::SubscriberExt};

use sylvia_iot_corelib::{
    logger::{self, Config, LoggerLayer},
    telemetry,
};

use super::set_env_var;
use crate::TestState;

/// The writer that collects log lines.
#[derive(Clone, Default)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Buffer {
    type Writer = Buffer;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

impl Buffer {
    /// To take the log lines.
    fn lines(&self) -> Vec<String> {
        let data = std::mem::take(&mut *self.0.lock().unwrap());
        String::from_utf8(data)
            .unwrap()
            .lines()
            .map(|line| line.to_string())
            .collect()
    }
}

/// Test [`logger::reg_args`].
pub fn reg_args(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    logger::reg_args(Command::new("test"));
    Ok(())
}

/// Test [`logger::read_args`].
pub fn read_args(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    // Default.
    let args = logger::reg_args(Command::new("test")).get_matches_from(vec!["test"]);
    let conf = logger::read_args(&args);
    expect(conf.level.as_deref()).to_equal(Some(logger::DEF_LEVEL))?;
    expect(conf.style.as_deref()).to_equal(Some(logger::DEF_STYLE))?;
    expect(conf.filter.as_deref()).to_equal(None)?;

    // Modified default by command-line arguments.
    let dataset = [
        ("off", "json", logger::LEVEL_OFF, logger::STYLE_JSON),
        ("error", "log4j", logger::LEVEL_ERROR, logger::STYLE_LOG4J),
        ("warn", "json", logger::LEVEL_WARN, logger::STYLE_JSON),
        ("info", "json", logger::LEVEL_INFO, logger::STYLE_JSON),
        ("debug", "json", logger::LEVEL_DEBUG, logger::STYLE_JSON),
    ];
    for (level, style, expect_level, expect_style) in dataset {
        let args = vec!["test", "--log.level", level, "--log.style", style];
        let args = logger::reg_args(Command::new("test")).get_matches_from(args);
        let conf = logger::read_args(&args);
        expect(conf.level.as_deref()).to_equal(Some(expect_level))?;
        expect(conf.style.as_deref()).to_equal(Some(expect_style))?;
    }
    let args = vec!["test", "--log.filter", "info,app=debug"];
    let args = logger::reg_args(Command::new("test")).get_matches_from(args);
    let conf = logger::read_args(&args);
    expect(conf.filter.as_deref()).to_equal(Some("info,app=debug"))?;

    // Clear command-line arguments.
    let args = logger::reg_args(Command::new("test")).get_matches_from(vec!["test"]);

    // Test wrong environment variables.
    set_env_var("LOG_LEVEL", "level");
    set_env_var("LOG_STYLE", "style");
    set_env_var("LOG_FILTER", "");
    let conf = logger::read_args(&args);
    expect(conf.level.as_deref()).to_equal(Some(logger::DEF_LEVEL))?;
    expect(conf.style.as_deref()).to_equal(Some(logger::DEF_STYLE))?;
    expect(conf.filter.as_deref()).to_equal(None)?;

    // Modified default by environment variables.
    let dataset = [
        ("off", "json", logger::LEVEL_OFF, logger::STYLE_JSON),
        ("error", "log4j", logger::LEVEL_ERROR, logger::STYLE_LOG4J),
        ("warn", "log4j", logger::LEVEL_WARN, logger::STYLE_LOG4J),
        ("info", "log4j", logger::LEVEL_INFO, logger::STYLE_LOG4J),
        ("debug", "log4j", logger::LEVEL_DEBUG, logger::STYLE_LOG4J),
    ];
    for (level, style, expect_level, expect_style) in dataset {
        set_env_var("LOG_LEVEL", level);
        set_env_var("LOG_STYLE", style);
        let conf = logger::read_args(&args);
        expect(conf.level.as_deref()).to_equal(Some(expect_level))?;
        expect(conf.style.as_deref()).to_equal(Some(expect_style))?;
    }
    set_env_var("LOG_FILTER", "warn");
    let conf = logger::read_args(&args);
    expect(conf.filter.as_deref()).to_equal(Some("warn"))?;

    // Test command-line arguments overwrite environment variables.
    let args = vec!["test", "--log.level", "warn", "--log.style", "log4j"];
    set_env_var("LOG_LEVEL", "debug");
    set_env_var("LOG_STYLE", "json");
    let args = logger::reg_args(Command::new("test")).get_matches_from(args);
    let conf = logger::read_args(&args);
    expect(conf.level.as_deref()).to_equal(Some(logger::LEVEL_WARN))?;
    expect(conf.style.as_deref()).to_equal(Some(logger::STYLE_LOG4J))?;
    set_env_var("LOG_FILTER", "");
    Ok(())
}

/// Test [`logger::apply_default`].
pub fn apply_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conf = logger::apply_default(&Config::default());
    expect(conf.level.as_deref()).to_equal(Some(logger::DEF_LEVEL))?;
    expect(conf.style.as_deref()).to_equal(Some(logger::DEF_STYLE))?;
    expect(conf.filter.as_deref()).to_equal(None)?;

    let dataset = [
        (
            "level",
            "style",
            "",
            logger::DEF_LEVEL,
            logger::DEF_STYLE,
            None,
        ),
        ("off", "json", "warn", "off", "json", Some("warn")),
        ("error", "log4j", "", "error", "log4j", None),
        ("warn", "log4j", "", "warn", "log4j", None),
        ("info", "log4j", "", "info", "log4j", None),
        ("debug", "log4j", "", "debug", "log4j", None),
    ];
    for (level, style, filter, expect_level, expect_style, expect_filter) in dataset {
        let conf = logger::apply_default(&Config {
            level: Some(level.to_string()),
            style: Some(style.to_string()),
            filter: Some(filter.to_string()),
        });
        expect(conf.level.as_deref()).to_equal(Some(expect_level))?;
        expect(conf.style.as_deref()).to_equal(Some(expect_style))?;
        expect(conf.filter.as_deref()).to_equal(expect_filter)?;
    }
    Ok(())
}

/// Test [`LoggerLayer`] access logs.
pub fn logger_layer(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let buffer = Buffer::default();
    let subscriber = Registry::default()
        .with(EnvFilter::new("info"))
        .with(logger::fmt_layer(logger::STYLE_JSON, buffer.clone()));
    let _guard = tracing::subscriber::set_default(subscriber);

    let runtime = Builder::new_current_thread().enable_all().build().unwrap();
    let app = Router::new()
        .route(
            "/auth/oauth2/authorize",
            routing::get(|| async { StatusCode::OK }),
        )
        .route("/api/v1/list", routing::get(|| async { StatusCode::OK }))
        .route(
            "/api/v1/warn",
            routing::get(|| async { StatusCode::NOT_FOUND }),
        )
        .route(
            "/api/v1/error",
            routing::get(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        )
        .route("/static", routing::get(|| async { StatusCode::OK }))
        .layer(LoggerLayer::new());
    let server = TestServer::new(app);

    // The query values of OAuth2 APIs are removed and the others are kept.
    let dataset = [
        (
            "/auth/oauth2/authorize?response_type=code&session_id=secret&&flag",
            "/auth/oauth2/authorize?response_type&session_id&flag",
            "info",
            200,
        ),
        (
            "/auth/oauth2/authorize",
            "/auth/oauth2/authorize",
            "info",
            200,
        ),
        (
            "/api/v1/list?limit=10&offset=5",
            "/api/v1/list?limit=10&offset=5",
            "info",
            200,
        ),
        ("/api/v1/warn", "/api/v1/warn", "warn", 404),
        ("/api/v1/error", "/api/v1/error", "error", 500),
    ];
    for (uri, expect_uri, expect_level, expect_status) in dataset {
        let req = server.get(uri);
        let resp = runtime.block_on(async { req.await });
        expect(resp.status_code().as_u16()).to_equal(expect_status)?;
        let lines = buffer.lines();
        expect(lines.len()).to_equal(1)?;
        let line: Map<String, Value> =
            serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
        let url = line.get("url").and_then(|v| v.as_str()).unwrap_or("");
        if !url.ends_with(expect_uri) {
            return Err(format!("log URI {} not match {}", url, expect_uri));
        }
        expect(line.get("level").and_then(|v| v.as_str())).to_equal(Some(expect_level))?;
        let status = expect_status.to_string();
        expect(line.get("status").and_then(|v| v.as_str())).to_equal(Some(status.as_str()))?;
        expect(line.get("method").and_then(|v| v.as_str())).to_equal(Some("GET"))?;
        expect(line.get("latencyMs").and_then(|v| v.as_i64()).is_some()).to_equal(true)?;
    }

    // Paths not matching the filter are not logged.
    let req = server.get("/static");
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;
    expect(buffer.lines().len()).to_equal(0)?;

    // log4j style.
    let buffer = Buffer::default();
    let subscriber = Registry::default()
        .with(EnvFilter::new("info"))
        .with(logger::fmt_layer(logger::STYLE_LOG4J, buffer.clone()));
    let _guard = tracing::subscriber::set_default(subscriber);
    let req = server.get("/api/v1/warn");
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NOT_FOUND)?;
    let lines = buffer.lines();
    expect(lines.len()).to_equal(1)?;
    expect(lines[0].contains(" WARN [] 404 GET /api/v1/warn (")).to_equal(true)
}

/// Test [`LoggerLayer`] with the remote address.
pub fn logger_layer_remote(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let buffer = Buffer::default();
    let subscriber = Registry::default()
        .with(EnvFilter::new("info"))
        .with(logger::fmt_layer(logger::STYLE_JSON, buffer.clone()));
    let _guard = tracing::subscriber::set_default(subscriber);

    let runtime = Builder::new_current_thread().enable_all().build().unwrap();
    let mut app = Router::new()
        .route("/api/v1/list", routing::get(|| async { StatusCode::OK }))
        .layer(LoggerLayer::new());
    let mut req = Request::builder()
        .uri("/api/v1/list")
        .body(Body::empty())
        .map_err(|e| e.to_string())?;
    let remote: SocketAddr = "127.0.0.1:1080"
        .parse()
        .map_err(|e: std::net::AddrParseError| e.to_string())?;
    req.extensions_mut().insert(ConnectInfo(remote));
    let resp = runtime.block_on(async { app.call(req).await });
    match resp {
        Err(e) => return Err(format!("request error: {}", e)),
        Ok(resp) => expect(resp.status()).to_equal(StatusCode::OK)?,
    }
    let lines = buffer.lines();
    expect(lines.len()).to_equal(1)?;
    let line: Map<String, Value> = serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
    expect(line.get("remote").and_then(|v| v.as_str())).to_equal(Some("127.0.0.1:1080"))
}

/// Test the formats of normal logs.
pub fn formats(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    // Logs of `log` records are forwarded to the current subscriber.
    let _ = tracing_log::LogTracer::init();

    let json = Buffer::default();
    let log4j = Buffer::default();
    let subscriber = Registry::default()
        .with(EnvFilter::new("info"))
        .with(logger::fmt_layer(logger::STYLE_JSON, json.clone()))
        .with(logger::fmt_layer(logger::STYLE_LOG4J, log4j.clone()));
    let _guard = tracing::subscriber::set_default(subscriber);

    // Messages with fields.
    warn!(key = "value", "a \"msg\"");
    let lines = json.lines();
    expect(lines.len()).to_equal(1)?;
    let line: Map<String, Value> = serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
    expect(line.get("level").and_then(|v| v.as_str())).to_equal(Some("warn"))?;
    expect(line.get("msg").and_then(|v| v.as_str())).to_equal(Some("a \"msg\" key=value"))?;
    let module = line.get("module").and_then(|v| v.as_str()).unwrap_or("");
    expect(module.contains("logger.rs:")).to_equal(true)?;
    expect(line.get("traceId").is_none()).to_equal(true)?;
    let lines = log4j.lines();
    expect(lines.len()).to_equal(1)?;
    expect(lines[0].ends_with(" a \\\"msg\\\" key=value")).to_equal(true)?;
    expect(lines[0].contains(" WARN [")).to_equal(true)?;

    // Messages with fields only.
    info!(key = 1);
    let lines = json.lines();
    let line: Map<String, Value> = serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
    expect(line.get("msg").and_then(|v| v.as_str())).to_equal(Some("key=1"))?;
    let _ = log4j.lines();

    // String messages such as the internal logs of OpenTelemetry.
    info!(message = "text", key = 1);
    let lines = json.lines();
    let line: Map<String, Value> = serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
    expect(line.get("msg").and_then(|v| v.as_str())).to_equal(Some("text key=1"))?;
    let _ = log4j.lines();

    // Module names from the files of `log` records. Third-party crates in the registry are ignored.
    let registry = "/home/user/.cargo/registry/src/index.crates.io-0/general-mq-0.5.0/src/lib.rs";
    let dataset = [
        (
            "general_mq::queue",
            Some(registry),
            Some(10),
            Some("general-mq-0.5.0/src/lib.rs:10"),
        ),
        (
            "general_mq::queue",
            Some(registry),
            None,
            Some("general-mq-0.5.0/src/lib.rs"),
        ),
        (
            "app::module",
            Some("src/main.rs"),
            Some(20),
            Some("src/main.rs:20"),
        ),
        ("app::module", None, None, Some("app::module")),
        (
            "tokio::runtime",
            Some("/registry/tokio/src/lib.rs"),
            Some(1),
            None,
        ),
    ];
    for (module, file, line, expect_module) in dataset {
        log_record(module, file, line);
        let lines = json.lines();
        let _ = log4j.lines();
        match expect_module {
            None => expect(lines.len()).to_equal(0)?,
            Some(expect_module) => {
                expect(lines.len()).to_equal(1)?;
                let line: Map<String, Value> =
                    serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
                expect(line.get("module").and_then(|v| v.as_str()))
                    .to_equal(Some(expect_module))?;
                expect(line.get("msg").and_then(|v| v.as_str())).to_equal(Some("record"))?;
            }
        }
    }
    Ok(())
}

/// Test trace IDs in logs.
pub fn trace_ids(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let provider = SdkTracerProvider::builder().build();
    let json = Buffer::default();
    let log4j = Buffer::default();
    let subscriber = Registry::default()
        .with(EnvFilter::new("info"))
        .with(logger::fmt_layer(logger::STYLE_JSON, json.clone()))
        .with(logger::fmt_layer(logger::STYLE_LOG4J, log4j.clone()))
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    let _guard = tracing::subscriber::set_default(subscriber);

    info_span!("span").in_scope(|| info!("in span"));
    let lines = json.lines();
    let line: Map<String, Value> = serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
    let trace_id = line.get("traceId").and_then(|v| v.as_str()).unwrap_or("");
    if trace_id.len() != 32 {
        return Err(format!("no trace ID: {:?}", lines));
    }
    expect(line.get("spanId").and_then(|v| v.as_str()).map(|v| v.len())).to_equal(Some(16))?;
    let lines = log4j.lines();
    expect(lines[0].ends_with(format!(" trace={}", trace_id).as_str())).to_equal(true)?;

    // Access logs.
    let runtime = Builder::new_current_thread().enable_all().build().unwrap();
    let app = Router::new()
        .route("/api/v1/list", routing::get(|| async { StatusCode::OK }))
        .layer(LoggerLayer::new());
    let server = TestServer::new(app);
    let req = server.get("/api/v1/list");
    let _ = runtime.block_on(async { req.await });
    let lines = json.lines();
    let line: Map<String, Value> = serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
    expect(line.get("traceId").is_some()).to_equal(true)?;
    let lines = log4j.lines();
    expect(lines[0].contains(" trace=")).to_equal(true)?;

    // No trace IDs for invalid span contexts such as spans of the no-op tracer.
    let subscriber = Registry::default()
        .with(logger::fmt_layer(logger::STYLE_JSON, json.clone()))
        .with(tracing_opentelemetry::layer());
    let _guard = tracing::subscriber::set_default(subscriber);
    info_span!("span").in_scope(|| info!("in span"));
    let lines = json.lines();
    let line: Map<String, Value> = serde_json::from_str(&lines[0]).map_err(|e| e.to_string())?;
    expect(line.get("traceId").is_none()).to_equal(true)
}

/// Test [`logger::init`] with telemetry. This sets the global subscriber, so this is run once
/// before the telemetry tests.
pub fn init(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    // The runtime runs the span exporter for the rest tests.
    let runtime: &'static Runtime = Box::leak(Box::new(Runtime::new().unwrap()));
    let _enter = runtime.enter();

    let conf = Config {
        level: Some("info".to_string()),
        style: Some(logger::STYLE_LOG4J.to_string()),
        filter: None,
    };
    let telemetry_conf = telemetry::Config {
        endpoint: Some("http://127.0.0.1:1/".to_string()),
        api_sample_ratio: Some(1.0),
        mq_sample_ratio: Some(1.0),
        mq_propagation: Some(true),
    };
    logger::init("test", &conf, &telemetry_conf, None);

    // The global subscriber and the telemetry have been set, an invalid filter uses the default
    // level, and an invalid endpoint does not export spans.
    let conf = Config {
        filter: Some("[".to_string()),
        ..Default::default()
    };
    let telemetry_conf = telemetry::Config {
        endpoint: Some("not a uri".to_string()),
        ..Default::default()
    };
    logger::init("test", &conf, &telemetry_conf, None);

    // The default level without the filter and the level, and no endpoint does not export spans.
    logger::init(
        "test",
        &Config::default(),
        &telemetry::Config::default(),
        None,
    );
    Ok(())
}

/// To log a `log` record with the module, the file and the line.
fn log_record(module: &str, file: Option<&str>, line: Option<u32>) {
    log::logger().log(
        &Record::builder()
            .args(format_args!("record"))
            .level(Level::Warn)
            .target(module)
            .module_path(Some(module))
            .file(file)
            .line(line)
            .build(),
    );
}
