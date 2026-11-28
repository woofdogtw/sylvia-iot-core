use std::{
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
use log::{Level, LevelFilter, Log, Metadata, Record};
use log4rs::encode::{Encode, writer::simple::SimpleWriter};
use serde_json::{Map, Value};
use tokio::runtime::Runtime;
use tower::Service;

use sylvia_iot_corelib::logger::{self, Config, JsonEncoder, Log4jEncoder, LoggerLayer};

use super::set_env_var;
use crate::TestState;

/// The logger to collect HTTP logs from [`LoggerLayer`].
struct TestLogger {
    messages: Arc<Mutex<Vec<String>>>,
}

impl Log for TestLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.target() == logger::SYLVIA_IOT_LOGGER_NAME
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            self.messages
                .lock()
                .unwrap()
                .push(record.args().to_string());
        }
    }

    fn flush(&self) {}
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
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::DEF_LEVEL)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::DEF_STYLE)?;

    // Modified default by command-line arguments.
    let args = vec!["test", "--log.level", "off", "--log.style", "json"];
    let args = logger::reg_args(Command::new("test")).get_matches_from(args);
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_OFF)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::STYLE_JSON)?;

    let args = vec!["test", "--log.level", "error", "--log.style", "log4j"];
    let args = logger::reg_args(Command::new("test")).get_matches_from(args);
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_ERROR)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::STYLE_LOG4J)?;

    let args = vec!["test", "--log.level", "warn"];
    let args = logger::reg_args(Command::new("test")).get_matches_from(args);
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_WARN)?;

    let args = vec!["test", "--log.level", "info"];
    let args = logger::reg_args(Command::new("test")).get_matches_from(args);
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_INFO)?;

    let args = vec!["test", "--log.level", "debug"];
    let args = logger::reg_args(Command::new("test")).get_matches_from(args);
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_DEBUG)?;

    // Clear command-line arguments.
    let args = logger::reg_args(Command::new("test")).get_matches_from(vec!["test"]);

    // Test wrong environment variables.
    set_env_var("LOG_LEVEL", "level");
    set_env_var("LOG_STYLE", "style");
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::DEF_LEVEL)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::DEF_STYLE)?;

    // Modified default by environment variables.
    set_env_var("LOG_LEVEL", "off");
    set_env_var("LOG_STYLE", "json");
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_OFF)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::STYLE_JSON)?;

    set_env_var("LOG_LEVEL", "error");
    set_env_var("LOG_STYLE", "log4j");
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_ERROR)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::STYLE_LOG4J)?;

    set_env_var("LOG_LEVEL", "warn");
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_WARN)?;

    set_env_var("LOG_LEVEL", "info");
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_INFO)?;

    set_env_var("LOG_LEVEL", "debug");
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_DEBUG)?;

    // Test command-line arguments overwrite environment variables.
    let args = vec!["test", "--log.level", "warn", "--log.style", "log4j"];
    set_env_var("LOG_LEVEL", "debug");
    set_env_var("LOG_STYLE", "json");
    let args = logger::reg_args(Command::new("test")).get_matches_from(args);
    let conf = logger::read_args(&args);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::LEVEL_WARN)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::STYLE_LOG4J)
}

/// Test [`logger::apply_default`].
pub fn apply_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conf = Config {
        ..Default::default()
    };
    let conf = logger::apply_default(&conf);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::DEF_LEVEL)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::DEF_STYLE)?;

    let conf = Config {
        level: Some("level".to_string()),
        style: Some("style".to_string()),
    };
    let conf = logger::apply_default(&conf);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal(logger::DEF_LEVEL)?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal(logger::DEF_STYLE)?;

    let conf = Config {
        level: Some("off".to_string()),
        style: Some("json".to_string()),
    };
    let conf = logger::apply_default(&conf);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal("off")?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal("json")?;

    let conf = Config {
        level: Some("info".to_string()),
        style: Some("log4j".to_string()),
    };
    let conf = logger::apply_default(&conf);
    expect(conf.level.is_some()).to_equal(true)?;
    expect(conf.level.as_ref().unwrap().as_str()).to_equal("info")?;
    expect(conf.style.is_some()).to_equal(true)?;
    expect(conf.style.as_ref().unwrap().as_str()).to_equal("log4j")
}

/// Test [`LoggerLayer`].
pub fn logger_layer(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let messages = Arc::new(Mutex::new(vec![]));
    let test_logger = TestLogger {
        messages: messages.clone(),
    };
    if let Err(e) = log::set_boxed_logger(Box::new(test_logger)) {
        return Err(format!("set logger error: {}", e));
    }
    log::set_max_level(LevelFilter::Info);

    let runtime = Runtime::new().unwrap();
    let app = Router::new()
        .route(
            "/auth/oauth2/authorize",
            routing::get(|| async { StatusCode::OK }),
        )
        .route("/api/v1/list", routing::get(|| async { StatusCode::OK }))
        .layer(LoggerLayer::new());
    let server = TestServer::new(app);

    // The query values of OAuth2 APIs are removed and the others are kept.
    let dataset = [
        (
            "/auth/oauth2/authorize?response_type=code&session_id=secret&&flag",
            "/auth/oauth2/authorize?response_type&session_id&flag",
        ),
        ("/auth/oauth2/authorize", "/auth/oauth2/authorize"),
        (
            "/api/v1/list?limit=10&offset=5",
            "/api/v1/list?limit=10&offset=5",
        ),
    ];
    for (uri, expect_uri) in dataset {
        messages.lock().unwrap().clear();
        let req = server.get(uri);
        let resp = runtime.block_on(async { req.await });
        expect(resp.status_code()).to_equal(StatusCode::OK)?;
        let messages = { messages.lock().unwrap().clone() };
        expect(messages.len()).to_equal(1)?;
        // The message format is `[remote] [status] [latency] [uri] [method]`.
        let log_uri = messages[0].split(' ').nth(3).unwrap_or("");
        if !log_uri.ends_with(expect_uri) {
            return Err(format!("log URI {} not match {}", log_uri, expect_uri));
        }
    }
    Ok(())
}

/// Test [`JsonEncoder`] and [`Log4jEncoder`].
pub fn encoders(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let json = JsonEncoder::new("test");
    let log4j = Log4jEncoder::new("test");
    let http = logger::SYLVIA_IOT_LOGGER_NAME;

    // Records without the module are ignored.
    expect(encode(&json, None, None, None, Level::Info, "msg")?.as_str()).to_equal("")?;
    expect(encode(&log4j, None, None, None, Level::Info, "msg")?.as_str()).to_equal("")?;

    // HTTP logs with levels from the status code.
    for (status, level) in [("200", "info"), ("404", "warn"), ("500", "error")] {
        let msg = format!("127.0.0.1:1 {} 5 /api/v1/user GET", status);
        let out = encode(&json, Some(http), None, None, Level::Info, &msg)?;
        let out: Map<String, Value> = serde_json::from_str(&out).map_err(|e| e.to_string())?;
        expect(out.get("level").and_then(|v| v.as_str())).to_equal(Some(level))?;
        expect(out.get("status").and_then(|v| v.as_str())).to_equal(Some(status))?;
        expect(out.get("latencyMs").and_then(|v| v.as_i64())).to_equal(Some(5))?;
        let out = encode(&log4j, Some(http), None, None, Level::Info, &msg)?;
        expect(out.contains(&format!(" {} ", level.to_uppercase()))).to_equal(true)?;
    }
    let msg = "127.0.0.1:1 200 latency /oauth2/token POST";
    let out = encode(
        &json,
        Some(logger::ACTIX_LOGGER_NAME),
        None,
        None,
        Level::Info,
        msg,
    )?;
    let out: Map<String, Value> = serde_json::from_str(&out).map_err(|e| e.to_string())?;
    expect(out.get("latencyMs").and_then(|v| v.as_i64())).to_equal(Some(-1))?;

    // HTTP logs not matching the filter or with missing fields are ignored.
    let msgs = [
        "127.0.0.1:1 200 5 /static/index.html GET",
        "127.0.0.1:1",
        "127.0.0.1:1 200",
        "127.0.0.1:1 200 5",
        "127.0.0.1:1 200 5 /api/v1/user",
    ];
    for msg in msgs {
        expect(encode(&json, Some(http), None, None, Level::Info, msg)?.as_str()).to_equal("")?;
        expect(encode(&log4j, Some(http), None, None, Level::Info, msg)?.as_str()).to_equal("")?;
    }

    // Normal logs with the module names from the files.
    let registry = "/home/user/.cargo/registry/src/index.crates.io-0/general-mq-0.5.0/src/lib.rs";
    let dataset = [
        (
            Some("general_mq::queue"),
            Some(registry),
            Some(10),
            Some("general-mq-0.5.0/src/lib.rs:10"),
        ),
        (
            Some("general_mq::queue"),
            Some(registry),
            None,
            Some("general-mq-0.5.0/src/lib.rs"),
        ),
        (
            Some("app::module"),
            Some("src/main.rs"),
            Some(20),
            Some("src/main.rs:20"),
        ),
        (Some("app::module"), None, None, Some("app::module")),
        (
            Some("tokio::runtime"),
            Some("/registry/tokio/src/lib.rs"),
            Some(1),
            None,
        ),
    ];
    for (module, file, line, expect_module) in dataset {
        let out = encode(&json, module, file, line, Level::Warn, "a \"msg\"")?;
        match expect_module {
            None => expect(out.as_str()).to_equal("")?,
            Some(expect_module) => {
                let out: Map<String, Value> =
                    serde_json::from_str(&out).map_err(|e| e.to_string())?;
                expect(out.get("module").and_then(|v| v.as_str())).to_equal(Some(expect_module))?;
                expect(out.get("level").and_then(|v| v.as_str())).to_equal(Some("warn"))?;
                expect(out.get("msg").and_then(|v| v.as_str())).to_equal(Some("a \"msg\""))?;
            }
        }
        let out = encode(&log4j, module, file, line, Level::Warn, "a \"msg\"")?;
        match expect_module {
            None => expect(out.as_str()).to_equal("")?,
            Some(expect_module) => {
                let expect_str = format!(" WARN [{}] a \\\"msg\\\"\n", expect_module);
                expect(out.ends_with(&expect_str)).to_equal(true)?;
            }
        }
    }
    Ok(())
}

/// Test [`logger::init`]. The global logger has been set by [`logger_layer`], so this only checks
/// that all configurations do not panic.
pub fn init(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let levels = [
        None,
        Some("off"),
        Some("error"),
        Some("warn"),
        Some("info"),
        Some("debug"),
        Some("unknown"),
    ];
    for level in levels {
        for style in [None, Some(logger::STYLE_JSON), Some(logger::STYLE_LOG4J)] {
            let conf = Config {
                level: level.map(|v| v.to_string()),
                style: style.map(|v| v.to_string()),
            };
            logger::init("test", &conf);
        }
    }
    Ok(())
}

/// Test [`LoggerLayer`] with the remote address.
pub fn logger_layer_remote(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let runtime = Runtime::new().unwrap();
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
        Err(e) => Err(format!("request error: {}", e)),
        Ok(resp) => expect(resp.status()).to_equal(StatusCode::OK),
    }
}

/// To encode a record with the encoder and return the output.
fn encode(
    encoder: &dyn Encode,
    module: Option<&str>,
    file: Option<&str>,
    line: Option<u32>,
    level: Level,
    msg: &str,
) -> Result<String, String> {
    let mut writer = SimpleWriter(vec![]);
    encoder
        .encode(
            &mut writer,
            &Record::builder()
                .args(format_args!("{}", msg))
                .level(level)
                .module_path(module)
                .file(file)
                .line(line)
                .build(),
        )
        .map_err(|e| e.to_string())?;
    String::from_utf8(writer.0).map_err(|e| e.to_string())
}
