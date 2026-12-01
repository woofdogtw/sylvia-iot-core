use std::{net::TcpListener, sync::Mutex};

use axum::{
    Router,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::IntoResponse,
    routing,
};
use axum_test::TestServer;
use clap::Command;
use laboratory::{SpecContext, expect};
use opentelemetry::{
    Context, global,
    propagation::{Extractor, Injector, TextMapPropagator, text_map_propagator::FieldIter},
    trace::TraceContextExt,
};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    runtime::Runtime,
};
use tracing::info_span;
use tracing_opentelemetry::OpenTelemetrySpanExt;

use sylvia_iot_corelib::telemetry::{self, Config, Settings, SettingsUpdates};

use super::set_env_var;
use crate::TestState;

/// The propagator that records the header names of the extractor.
#[derive(Debug)]
struct KeysPropagator;

/// The header names recorded by [`KeysPropagator`].
static KEYS: Mutex<Vec<String>> = Mutex::new(vec![]);

/// Test [`telemetry::settings`] and other functions before the initialization.
pub fn before_init(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    expect(telemetry::settings()).to_equal(Settings {
        log_filter: "".to_string(),
        api_sample_ratio: telemetry::DEF_API_SAMPLE_RATIO,
        mq_sample_ratio: telemetry::DEF_MQ_SAMPLE_RATIO,
        mq_propagation: telemetry::DEF_MQ_PROPAGATION,
    })?;
    let updates = SettingsUpdates::default();
    expect(telemetry::update_settings(&updates).is_err()).to_equal(true)?;
    expect(telemetry::http_headers().len()).to_equal(0)?;
    expect(telemetry::mq_headers().len()).to_equal(0)?;
    let _ = telemetry::mq_span("queue", &[("traceparent", "value")]);
    telemetry::shutdown();
    Ok(())
}

/// Test [`telemetry::reg_args`].
pub fn reg_args(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    telemetry::reg_args(Command::new("test"));
    Ok(())
}

/// Test [`telemetry::read_args`].
pub fn read_args(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let args = telemetry::reg_args(Command::new("test")).get_matches_from(vec!["test"]);
    let conf = telemetry::read_args(&args);
    expect(conf.endpoint).to_equal(None)?;
    expect(conf.api_sample_ratio).to_equal(Some(telemetry::DEF_API_SAMPLE_RATIO))?;
    expect(conf.mq_sample_ratio).to_equal(Some(telemetry::DEF_MQ_SAMPLE_RATIO))?;
    expect(conf.mq_propagation).to_equal(Some(telemetry::DEF_MQ_PROPAGATION))?;

    let args = vec![
        "test",
        "--telemetry.endpoint",
        "http://localhost:4318",
        "--telemetry.apisampleratio",
        "0.5",
        "--telemetry.mqsampleratio",
        "0.1",
        "--telemetry.mqpropagation",
        "false",
    ];
    let args = telemetry::reg_args(Command::new("test")).get_matches_from(args);
    let conf = telemetry::read_args(&args);
    expect(conf.endpoint.as_deref()).to_equal(Some("http://localhost:4318"))?;
    expect(conf.api_sample_ratio).to_equal(Some(0.5))?;
    expect(conf.mq_sample_ratio).to_equal(Some(0.1))?;
    expect(conf.mq_propagation).to_equal(Some(false))?;

    let args = vec!["test", "--telemetry.apisampleratio", "2"];
    let result = telemetry::reg_args(Command::new("test")).try_get_matches_from(args);
    expect(result.is_err()).to_equal(true)?;

    // Environment variables.
    let args = telemetry::reg_args(Command::new("test")).get_matches_from(vec!["test"]);
    set_env_var("TELEMETRY_ENDPOINT", "http://otel:4318");
    set_env_var("TELEMETRY_API_SAMPLE_RATIO", "0.2");
    set_env_var("TELEMETRY_MQ_SAMPLE_RATIO", "0.3");
    set_env_var("TELEMETRY_MQ_PROPAGATION", "false");
    let conf = telemetry::read_args(&args);
    expect(conf.endpoint.as_deref()).to_equal(Some("http://otel:4318"))?;
    expect(conf.api_sample_ratio).to_equal(Some(0.2))?;
    expect(conf.mq_sample_ratio).to_equal(Some(0.3))?;
    expect(conf.mq_propagation).to_equal(Some(false))?;

    set_env_var("TELEMETRY_ENDPOINT", "");
    set_env_var("TELEMETRY_API_SAMPLE_RATIO", "-1");
    set_env_var("TELEMETRY_MQ_SAMPLE_RATIO", "ratio");
    set_env_var("TELEMETRY_MQ_PROPAGATION", "propagation");
    let conf = telemetry::read_args(&args);
    expect(conf.endpoint).to_equal(None)?;
    expect(conf.api_sample_ratio).to_equal(Some(telemetry::DEF_API_SAMPLE_RATIO))?;
    expect(conf.mq_sample_ratio).to_equal(Some(telemetry::DEF_MQ_SAMPLE_RATIO))?;
    expect(conf.mq_propagation).to_equal(Some(telemetry::DEF_MQ_PROPAGATION))
}

/// Test [`telemetry::apply_default`].
pub fn apply_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conf = telemetry::apply_default(&Config {
        endpoint: Some("http://localhost:4318".to_string()),
        api_sample_ratio: Some(1.5),
        mq_sample_ratio: Some(0.0),
        mq_propagation: Some(false),
    });
    expect(conf.endpoint.as_deref()).to_equal(Some("http://localhost:4318"))?;
    expect(conf.api_sample_ratio).to_equal(Some(telemetry::DEF_API_SAMPLE_RATIO))?;
    expect(conf.mq_sample_ratio).to_equal(Some(0.0))?;
    expect(conf.mq_propagation).to_equal(Some(false))
}

/// Test [`telemetry::settings`] and [`telemetry::update_settings`].
pub fn settings(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    expect(telemetry::settings()).to_equal(Settings {
        log_filter: "info".to_string(),
        api_sample_ratio: 1.0,
        mq_sample_ratio: 1.0,
        mq_propagation: true,
    })?;

    for (api, mq) in [(Some(1.5), None), (None, Some(-0.1))] {
        let updates = SettingsUpdates {
            api_sample_ratio: api,
            mq_sample_ratio: mq,
            ..Default::default()
        };
        expect(telemetry::update_settings(&updates).is_err()).to_equal(true)?;
    }
    let updates = SettingsUpdates {
        log_filter: Some("[".to_string()),
        ..Default::default()
    };
    expect(telemetry::update_settings(&updates).is_err()).to_equal(true)?;

    let updates = SettingsUpdates {
        log_filter: Some("warn".to_string()),
        api_sample_ratio: Some(0.5),
        mq_sample_ratio: Some(0.25),
        mq_propagation: Some(false),
    };
    telemetry::update_settings(&updates)?;
    expect(telemetry::settings()).to_equal(Settings {
        log_filter: "warn".to_string(),
        api_sample_ratio: 0.5,
        mq_sample_ratio: 0.25,
        mq_propagation: false,
    })?;
    restore()
}

/// Test the propagation of HTTP and message queue headers.
pub fn propagation(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    // No headers without the current span.
    expect(telemetry::http_headers().len()).to_equal(0)?;
    expect(telemetry::mq_headers().len()).to_equal(0)?;

    let span = info_span!("parent");
    let trace_id = span.context().span().span_context().trace_id().to_string();
    let (http, mq) = span.in_scope(|| (telemetry::http_headers(), telemetry::mq_headers()));
    let traceparent = match http.get("traceparent").and_then(|v| v.to_str().ok()) {
        None => return Err("no traceparent in HTTP headers".to_string()),
        Some(value) => value.to_string(),
    };
    expect(traceparent.contains(trace_id.as_str())).to_equal(true)?;
    let mq_value = mq
        .iter()
        .find(|(name, _)| name == "traceparent")
        .map(|(_, value)| value.as_str());
    expect(mq_value).to_equal(Some(traceparent.as_str()))?;

    // Disable the propagation of message queues.
    let updates = SettingsUpdates {
        mq_propagation: Some(false),
        ..Default::default()
    };
    telemetry::update_settings(&updates)?;
    expect(span.in_scope(|| telemetry::mq_headers()).len()).to_equal(0)?;
    restore()?;

    // Continue the trace.
    let child = telemetry::mq_span("queue", &[("TraceParent", traceparent.as_str())]);
    let child_trace_id = child.context().span().span_context().trace_id().to_string();
    expect(child_trace_id.as_str()).to_equal(trace_id.as_str())?;
    let mut headers = HeaderMap::new();
    headers.insert(
        "traceparent",
        HeaderValue::from_str(traceparent.as_str()).unwrap(),
    );
    let child = telemetry::http_server_span("GET", "/api/v1/list", &headers);
    let child_trace_id = child.context().span().span_context().trace_id().to_string();
    expect(child_trace_id.as_str()).to_equal(trace_id.as_str())?;

    // New traces without headers.
    let root = telemetry::mq_span("queue", &[]);
    let root_trace_id = root.context().span().span_context().trace_id().to_string();
    expect(root_trace_id != trace_id).to_equal(true)?;

    // Propagators can get all header names of messages.
    global::set_text_map_propagator(KeysPropagator);
    let _ = telemetry::mq_span("queue", &[("traceparent", "value"), ("Name", "value")]);
    global::set_text_map_propagator(TraceContextPropagator::new());
    let keys = KEYS.lock().unwrap().clone();
    expect(keys).to_equal(vec!["traceparent".to_string(), "Name".to_string()])
}

/// Test sampling ratios of HTTP and message queue spans.
pub fn sampling(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let sampled = |span: tracing::Span| span.context().span().span_context().is_sampled();
    let headers = HeaderMap::new();

    let updates = SettingsUpdates {
        api_sample_ratio: Some(0.0),
        mq_sample_ratio: Some(0.0),
        ..Default::default()
    };
    telemetry::update_settings(&updates)?;
    expect(sampled(telemetry::http_server_span("GET", "/", &headers))).to_equal(false)?;
    expect(sampled(telemetry::mq_span("queue", &[]))).to_equal(false)?;

    // Children follow the sampled parents.
    let updates = SettingsUpdates {
        api_sample_ratio: Some(1.0),
        ..Default::default()
    };
    telemetry::update_settings(&updates)?;
    let parent = telemetry::http_server_span("GET", "/", &headers);
    expect(sampled(parent.clone())).to_equal(true)?;
    let mq = parent.in_scope(|| telemetry::mq_headers());
    let mq: Vec<(&str, &str)> = mq.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    expect(sampled(telemetry::mq_span("queue", &mq))).to_equal(true)?;

    // Ratios between 0 and 1 sample parts of traces.
    let updates = SettingsUpdates {
        api_sample_ratio: Some(0.5),
        ..Default::default()
    };
    telemetry::update_settings(&updates)?;
    let mut count = 0;
    for _ in 0..100 {
        if sampled(telemetry::http_server_span("GET", "/", &headers)) {
            count += 1;
        }
    }
    expect(count > 0 && count < 100).to_equal(true)?;
    restore()
}

/// Test [`telemetry::new_service`].
pub fn service(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let runtime = Runtime::new().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    runtime.spawn(async move {
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let app = Router::new().route("/tokeninfo", routing::get(tokeninfo));
        let _ = axum::serve(listener, app).await;
    });
    let auth_uri = format!("http://{}/tokeninfo", addr);
    let app = telemetry::new_service("/telemetry", reqwest::Client::new(), auth_uri);
    let server = TestServer::new(app);

    // Tokens.
    let dataset = [
        (None, StatusCode::BAD_REQUEST),
        (Some("user"), StatusCode::FORBIDDEN),
        (Some("bad"), StatusCode::UNAUTHORIZED),
        (Some("error"), StatusCode::SERVICE_UNAVAILABLE),
        (Some("json"), StatusCode::SERVICE_UNAVAILABLE),
    ];
    for (token, status) in dataset {
        let mut req = server.get("/telemetry");
        let mut patch = server.patch("/telemetry").json(&json!({"data": {}}));
        if let Some(token) = token {
            let value = HeaderValue::from_str(format!("Bearer {}", token).as_str()).unwrap();
            req = req.add_header(header::AUTHORIZATION, value.clone());
            patch = patch.add_header(header::AUTHORIZATION, value);
        }
        let resp = runtime.block_on(async { req.await });
        expect(resp.status_code()).to_equal(status)?;
        let resp = runtime.block_on(async { patch.await });
        expect(resp.status_code()).to_equal(status)?;
    }

    let admin = HeaderValue::from_static("Bearer admin");
    let req = server
        .get("/telemetry")
        .add_header(header::AUTHORIZATION, admin.clone());
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;
    let body: Map<String, Value> = resp.json();
    let data = body.get("data").and_then(|v| v.as_object()).cloned();
    let data = data.unwrap_or_default();
    expect(data.get("logFilter").and_then(|v| v.as_str())).to_equal(Some("info"))?;
    expect(data.get("mqPropagation").and_then(|v| v.as_bool())).to_equal(Some(true))?;

    let req = server
        .patch("/telemetry")
        .add_header(header::AUTHORIZATION, admin.clone())
        .json(&json!({"data": {"apiSampleRatio": 2.0}}));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;
    let req = server
        .patch("/telemetry")
        .add_header(header::AUTHORIZATION, admin)
        .json(&json!({"data": {"mqSampleRatio": 0.5}}));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;
    expect(telemetry::settings().mq_sample_ratio).to_equal(0.5)?;
    restore()?;

    // The response body of the authentication service is truncated.
    let app = telemetry::new_service(
        "/telemetry",
        reqwest::Client::new(),
        spawn_truncated_server(&runtime)?,
    );
    let server = TestServer::new(app);
    let req = server.get("/telemetry").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer admin"),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::SERVICE_UNAVAILABLE)?;

    // The authentication service is not available.
    let app = telemetry::new_service(
        "/telemetry",
        reqwest::Client::new(),
        "http://127.0.0.1:1/tokeninfo".to_string(),
    );
    let server = TestServer::new(app);
    let req = server.get("/telemetry").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_static("Bearer admin"),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::SERVICE_UNAVAILABLE)
}

/// Test [`telemetry::shutdown`].
pub fn shutdown(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    telemetry::shutdown();
    Ok(())
}

/// The token information API of the fake authentication service.
async fn tokeninfo(headers: HeaderMap) -> impl IntoResponse {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    match token {
        "Bearer admin" => (
            StatusCode::OK,
            json!({"data": {"roles": {"admin": true}}}).to_string(),
        ),
        "Bearer user" => (StatusCode::OK, json!({"data": {"roles": {}}}).to_string()),
        "Bearer bad" => (StatusCode::UNAUTHORIZED, "".to_string()),
        "Bearer json" => (StatusCode::OK, "{".to_string()),
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "".to_string()),
    }
}

/// To spawn a server that responds a body shorter than its `Content-Length` and returns the URI.
fn spawn_truncated_server(runtime: &Runtime) -> Result<String, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    runtime.spawn(async move {
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\n\r\n{")
                .await;
        }
    });
    Ok(format!("http://{}/tokeninfo", addr))
}

/// To restore the settings after tests.
fn restore() -> Result<(), String> {
    telemetry::update_settings(&SettingsUpdates {
        log_filter: Some("info".to_string()),
        api_sample_ratio: Some(1.0),
        mq_sample_ratio: Some(1.0),
        mq_propagation: Some(true),
    })
}

impl TextMapPropagator for KeysPropagator {
    fn inject_context(&self, _cx: &Context, _injector: &mut dyn Injector) {}

    fn extract_with_context(&self, cx: &Context, extractor: &dyn Extractor) -> Context {
        *KEYS.lock().unwrap() = extractor.keys().iter().map(|k| k.to_string()).collect();
        cx.clone()
    }

    fn fields(&self) -> FieldIter<'_> {
        FieldIter::new(&[])
    }
}
