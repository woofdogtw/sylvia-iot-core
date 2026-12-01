//! The top level configuration `telemetry` and OpenTelemetry tracing utilities.
//!
//! Spans are exported with OTLP over HTTP when `endpoint` is set. HTTP and message queue spans use
//! separate sampling ratios, and the context is propagated with W3C `traceparent` headers.

use std::{
    env,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use axum::{
    Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing,
};
use clap::{
    Arg, ArgMatches, Command,
    builder::{BoolValueParser, ValueParser},
};
use opentelemetry::{
    Context, KeyValue, global,
    propagation::{Extractor, Injector},
    trace::{Link, SpanKind, TraceContextExt, TraceId, TraceState, TracerProvider as _},
};
use opentelemetry_http::{HeaderExtractor, HeaderInjector};
use opentelemetry_otlp::{SpanExporter, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::{
    Resource,
    propagation::TraceContextPropagator,
    runtime,
    trace::{
        SamplingDecision, SamplingResult, SdkTracerProvider, ShouldSample,
        span_processor_with_async_runtime::BatchSpanProcessor,
    },
};
use serde::{Deserialize, Serialize};
use tracing::{Span, info_span};
use tracing_opentelemetry::{OpenTelemetryLayer, OpenTelemetrySpanExt};
use tracing_subscriber::registry::LookupSpan;

use crate::{err::ErrResp, http::Json, role::Role};

/// Telemetry configuration object.
#[derive(Default, Deserialize)]
pub struct Config {
    /// The OTLP HTTP endpoint such as `http://localhost:4318`. Spans are not exported if this is
    /// not set.
    pub endpoint: Option<String>,
    /// The sampling ratio (0.0 to 1.0) of HTTP request spans.
    ///
    /// Default is `1.0`.
    #[serde(rename = "apiSampleRatio")]
    pub api_sample_ratio: Option<f64>,
    /// The sampling ratio (0.0 to 1.0) of message queue spans.
    ///
    /// Default is `0.01`.
    #[serde(rename = "mqSampleRatio")]
    pub mq_sample_ratio: Option<f64>,
    /// To propagate the trace context with message queue headers.
    ///
    /// Default is `true`.
    #[serde(rename = "mqPropagation")]
    pub mq_propagation: Option<bool>,
}

/// The settings that can be changed at runtime.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Settings {
    /// The log filter in the `EnvFilter` syntax.
    #[serde(rename = "logFilter")]
    pub log_filter: String,
    /// See [`Config::api_sample_ratio`].
    #[serde(rename = "apiSampleRatio")]
    pub api_sample_ratio: f64,
    /// See [`Config::mq_sample_ratio`].
    #[serde(rename = "mqSampleRatio")]
    pub mq_sample_ratio: f64,
    /// See [`Config::mq_propagation`].
    #[serde(rename = "mqPropagation")]
    pub mq_propagation: bool,
}

/// The settings to change. `None` keeps the current value.
#[derive(Default, Deserialize)]
pub struct SettingsUpdates {
    #[serde(rename = "logFilter")]
    pub log_filter: Option<String>,
    #[serde(rename = "apiSampleRatio")]
    pub api_sample_ratio: Option<f64>,
    #[serde(rename = "mqSampleRatio")]
    pub mq_sample_ratio: Option<f64>,
    #[serde(rename = "mqPropagation")]
    pub mq_propagation: Option<bool>,
}

/// The response of `GET /telemetry`.
#[derive(Serialize)]
pub struct GetSettingsRes {
    pub data: Settings,
}

/// The request body of `PATCH /telemetry`.
#[derive(Deserialize)]
pub struct PatchSettingsReq {
    pub data: SettingsUpdates,
}

/// The state of the telemetry service to verify tokens.
#[derive(Clone)]
struct ServiceState {
    client: reqwest::Client,
    auth_uri: String,
}

/// The token information from the authentication service.
#[derive(Deserialize)]
struct TokenInfo {
    data: TokenInfoData,
}

#[derive(Deserialize)]
struct TokenInfoData {
    roles: std::collections::HashMap<String, bool>,
}

/// The sampler with ratios for HTTP and message queue spans. Child spans follow the parents.
#[derive(Clone, Debug)]
struct RatioSampler {
    api_ratio: Arc<AtomicU64>,
    mq_ratio: Arc<AtomicU64>,
}

/// The runtime state.
struct RuntimeState {
    api_ratio: Arc<AtomicU64>,
    mq_ratio: Arc<AtomicU64>,
    mq_propagation: AtomicBool,
    /// Spans are exported.
    enabled: bool,
    log_filter: Mutex<String>,
    set_filter: Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>,
    provider: Option<SdkTracerProvider>,
}

/// The injector and extractor of message queue headers.
struct MqHeaders<'a> {
    headers: Vec<(String, String)>,
    received: &'a [(&'a str, &'a str)],
}

pub const DEF_API_SAMPLE_RATIO: f64 = 1.0;
pub const DEF_MQ_SAMPLE_RATIO: f64 = 0.01;
pub const DEF_MQ_PROPAGATION: bool = true;

static STATE: OnceLock<RuntimeState> = OnceLock::new();

impl ShouldSample for RatioSampler {
    fn should_sample(
        &self,
        parent_context: Option<&Context>,
        trace_id: TraceId,
        _name: &str,
        span_kind: &SpanKind,
        _attributes: &[KeyValue],
        _links: &[Link],
    ) -> SamplingResult {
        let parent = parent_context
            .filter(|cx| cx.has_active_span())
            .map(|cx| cx.span().span_context().clone())
            .filter(|sc| sc.is_valid());
        let sampled = match parent.as_ref() {
            Some(sc) => sc.is_sampled(),
            None => {
                let ratio = match span_kind {
                    SpanKind::Producer | SpanKind::Consumer => &self.mq_ratio,
                    _ => &self.api_ratio,
                };
                ratio_sampled(trace_id, f64::from_bits(ratio.load(Ordering::Relaxed)))
            }
        };
        SamplingResult {
            decision: match sampled {
                false => SamplingDecision::Drop,
                true => SamplingDecision::RecordAndSample,
            },
            attributes: vec![],
            trace_state: match parent {
                None => TraceState::default(),
                Some(sc) => sc.trace_state().clone(),
            },
        }
    }
}

impl Injector for MqHeaders<'_> {
    fn set(&mut self, key: &str, value: String) {
        self.headers.push((key.to_string(), value));
    }
}

impl Extractor for MqHeaders<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.received
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| *value)
    }

    fn keys(&self) -> Vec<&str> {
        self.received.iter().map(|(name, _)| *name).collect()
    }
}

/// To register Clap arguments.
pub fn reg_args(cmd: Command) -> Command {
    cmd.arg(
        Arg::new("telemetry.endpoint")
            .long("telemetry.endpoint")
            .help("OTLP HTTP endpoint such as http://localhost:4318")
            .num_args(1),
    )
    .arg(
        Arg::new("telemetry.apisampleratio")
            .long("telemetry.apisampleratio")
            .help("Sampling ratio (0.0 to 1.0) of HTTP request spans")
            .num_args(1)
            .value_parser(ValueParser::new(parse_ratio)),
    )
    .arg(
        Arg::new("telemetry.mqsampleratio")
            .long("telemetry.mqsampleratio")
            .help("Sampling ratio (0.0 to 1.0) of message queue spans")
            .num_args(1)
            .value_parser(ValueParser::new(parse_ratio)),
    )
    .arg(
        Arg::new("telemetry.mqpropagation")
            .long("telemetry.mqpropagation")
            .help("Propagate the trace context with message queue headers")
            .num_args(1)
            .value_parser(BoolValueParser::new()),
    )
}

/// To read input arguments from command-line arguments and environment variables.
///
/// This function will call [`apply_default()`] to fill missing values so you do not need call it
/// again.
pub fn read_args(args: &ArgMatches) -> Config {
    apply_default(&Config {
        endpoint: match args.get_one::<String>("telemetry.endpoint") {
            None => env::var("TELEMETRY_ENDPOINT").ok(),
            Some(v) => Some(v.clone()),
        },
        api_sample_ratio: match args.get_one::<f64>("telemetry.apisampleratio") {
            None => env::var("TELEMETRY_API_SAMPLE_RATIO")
                .ok()
                .and_then(|v| parse_ratio(v.as_str()).ok()),
            Some(v) => Some(*v),
        },
        mq_sample_ratio: match args.get_one::<f64>("telemetry.mqsampleratio") {
            None => env::var("TELEMETRY_MQ_SAMPLE_RATIO")
                .ok()
                .and_then(|v| parse_ratio(v.as_str()).ok()),
            Some(v) => Some(*v),
        },
        mq_propagation: match args.get_one::<bool>("telemetry.mqpropagation") {
            None => env::var("TELEMETRY_MQ_PROPAGATION")
                .ok()
                .and_then(|v| v.parse::<bool>().ok()),
            Some(v) => Some(*v),
        },
    })
}

/// Fill missing configuration with default values.
pub fn apply_default(config: &Config) -> Config {
    Config {
        endpoint: config.endpoint.clone().filter(|v| v.len() > 0),
        api_sample_ratio: Some(valid_ratio(config.api_sample_ratio, DEF_API_SAMPLE_RATIO)),
        mq_sample_ratio: Some(valid_ratio(config.mq_sample_ratio, DEF_MQ_SAMPLE_RATIO)),
        mq_propagation: Some(config.mq_propagation.unwrap_or(DEF_MQ_PROPAGATION)),
    }
}

/// To get the current settings.
pub fn settings() -> Settings {
    match STATE.get() {
        None => Settings {
            log_filter: "".to_string(),
            api_sample_ratio: DEF_API_SAMPLE_RATIO,
            mq_sample_ratio: DEF_MQ_SAMPLE_RATIO,
            mq_propagation: DEF_MQ_PROPAGATION,
        },
        Some(state) => Settings {
            log_filter: state.log_filter.lock().unwrap().clone(),
            api_sample_ratio: f64::from_bits(state.api_ratio.load(Ordering::Relaxed)),
            mq_sample_ratio: f64::from_bits(state.mq_ratio.load(Ordering::Relaxed)),
            mq_propagation: state.mq_propagation.load(Ordering::Relaxed),
        },
    }
}

/// To change the settings of this process. The changes are lost after restarting.
pub fn update_settings(updates: &SettingsUpdates) -> Result<(), String> {
    for ratio in [updates.api_sample_ratio, updates.mq_sample_ratio] {
        if let Some(ratio) = ratio {
            if !(0.0..=1.0).contains(&ratio) {
                return Err("sample ratios must be 0.0 to 1.0".to_string());
            }
        }
    }
    let state = match STATE.get() {
        None => return Err("telemetry is not initialized".to_string()),
        Some(state) => state,
    };
    if let Some(filter) = updates.log_filter.as_ref() {
        (state.set_filter)(filter.as_str())?;
        *state.log_filter.lock().unwrap() = filter.clone();
    }
    if let Some(ratio) = updates.api_sample_ratio {
        state.api_ratio.store(ratio.to_bits(), Ordering::Relaxed);
    }
    if let Some(ratio) = updates.mq_sample_ratio {
        state.mq_ratio.store(ratio.to_bits(), Ordering::Relaxed);
    }
    if let Some(propagation) = updates.mq_propagation {
        state.mq_propagation.store(propagation, Ordering::Relaxed);
    }
    Ok(())
}

/// To create the service of `GET/PATCH {path}` for administrators to read and change the
/// [`Settings`] of this process. Tokens are verified with the authentication service's `auth_uri`
/// such as `http://localhost:1080/auth/api/v1/auth/tokeninfo`.
pub fn new_service(path: &str, client: reqwest::Client, auth_uri: String) -> Router {
    Router::new().route(
        path,
        routing::get(get_settings)
            .patch(patch_settings)
            .with_state(ServiceState { client, auth_uri }),
    )
}

/// `GET {path}` handler without authentication for services that verify tokens by themselves.
pub async fn get_settings_handler() -> impl IntoResponse {
    Json(GetSettingsRes { data: settings() })
}

/// `PATCH {path}` handler without authentication for services that verify tokens by themselves.
pub async fn patch_settings_handler(Json(body): Json<PatchSettingsReq>) -> impl IntoResponse {
    match update_settings(&body.data) {
        Err(e) => ErrResp::ErrParam(Some(e)).into_response(),
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
    }
}

/// To create the HTTP server span of the request and continue the trace of the client.
pub fn http_server_span(method: &str, path: &str, headers: &HeaderMap) -> Span {
    let span = info_span!(
        "http.request",
        otel.kind = "server",
        otel.name = format!("{} {}", method, path),
        http.request.method = method,
        url.path = path,
        http.response.status_code = tracing::field::Empty,
    );
    if is_enabled() {
        let cx = global::get_text_map_propagator(|p| p.extract(&HeaderExtractor(headers)));
        let _ = span.set_parent(cx);
    }
    span
}

/// To get the headers that carry the current trace context for HTTP requests.
pub fn http_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    if is_enabled() {
        let cx = Span::current().context();
        if cx.span().span_context().is_valid() {
            global::get_text_map_propagator(|p| {
                p.inject_context(&cx, &mut HeaderInjector(&mut headers))
            });
        }
    }
    headers
}

/// To get the headers that carry the current trace context for message queues. This returns
/// nothing if the propagation is disabled.
pub fn mq_headers() -> Vec<(String, String)> {
    match STATE.get() {
        Some(state) if state.enabled && state.mq_propagation.load(Ordering::Relaxed) => (),
        _ => return vec![],
    }
    let cx = Span::current().context();
    if !cx.span().span_context().is_valid() {
        return vec![];
    }
    let mut injector = MqHeaders {
        headers: vec![],
        received: &[],
    };
    global::get_text_map_propagator(|p| p.inject_context(&cx, &mut injector));
    injector.headers
}

/// To create the span of a received message and continue the trace of the sender.
pub fn mq_span(queue: &str, headers: &[(&str, &str)]) -> Span {
    let span = info_span!(
        "mq.message",
        otel.kind = "consumer",
        otel.name = queue,
        messaging.destination.name = queue,
    );
    if is_enabled() && headers.len() > 0 {
        let extractor = MqHeaders {
            headers: vec![],
            received: headers,
        };
        let cx = global::get_text_map_propagator(|p| p.extract(&extractor));
        let _ = span.set_parent(cx);
    }
    span
}

/// To flush and stop exporting spans. Call this before exiting the process.
pub fn shutdown() {
    if let Some(provider) = STATE.get().and_then(|state| state.provider.as_ref()) {
        if let Err(e) = provider.shutdown() {
            eprintln!("shutdown telemetry error: {}", e);
        }
    }
}

/// To initialize the state and create the OpenTelemetry layer if spans are exported. This is
/// called by [`crate::logger::init()`].
pub(crate) fn init<S>(
    proj_name: &str,
    conf: &Config,
    client: Option<reqwest::Client>,
    log_filter: &str,
    set_filter: Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>,
) -> Option<OpenTelemetryLayer<S, opentelemetry_sdk::trace::Tracer>>
where
    S: tracing::Subscriber + for<'span> LookupSpan<'span>,
{
    let conf = apply_default(conf);
    let api_ratio = Arc::new(AtomicU64::new(
        conf.api_sample_ratio
            .unwrap_or(DEF_API_SAMPLE_RATIO)
            .to_bits(),
    ));
    let mq_ratio = Arc::new(AtomicU64::new(
        conf.mq_sample_ratio
            .unwrap_or(DEF_MQ_SAMPLE_RATIO)
            .to_bits(),
    ));

    let provider = match conf.endpoint.as_ref() {
        None => None,
        Some(endpoint) => {
            let endpoint = format!("{}/v1/traces", endpoint.trim_end_matches('/'));
            let exporter = SpanExporter::builder()
                .with_http()
                .with_http_client(client.unwrap_or_default())
                .with_endpoint(endpoint)
                .build();
            match exporter {
                Err(e) => {
                    eprintln!("create telemetry exporter error: {}", e);
                    None
                }
                Ok(exporter) => {
                    let processor = BatchSpanProcessor::builder(exporter, runtime::Tokio).build();
                    let sampler = RatioSampler {
                        api_ratio: api_ratio.clone(),
                        mq_ratio: mq_ratio.clone(),
                    };
                    let resource = Resource::builder()
                        .with_service_name(proj_name.to_string())
                        .build();
                    Some(
                        SdkTracerProvider::builder()
                            .with_span_processor(processor)
                            .with_sampler(sampler)
                            .with_resource(resource)
                            .build(),
                    )
                }
            }
        }
    };
    if provider.is_some() {
        global::set_text_map_propagator(TraceContextPropagator::new());
    }
    let layer = provider.as_ref().map(|provider| {
        tracing_opentelemetry::layer().with_tracer(provider.tracer(proj_name.to_string()))
    });

    let state = RuntimeState {
        api_ratio,
        mq_ratio,
        mq_propagation: AtomicBool::new(conf.mq_propagation.unwrap_or(DEF_MQ_PROPAGATION)),
        enabled: provider.is_some(),
        log_filter: Mutex::new(log_filter.to_string()),
        set_filter,
        provider,
    };
    if STATE.set(state).is_err() {
        eprintln!("telemetry has been initialized");
        return None;
    }
    layer
}

/// `GET {path}` handler.
async fn get_settings(State(state): State<ServiceState>, headers: HeaderMap) -> Response {
    if let Err(e) = check_admin(&state, &headers).await {
        return e.into_response();
    }
    get_settings_handler().await.into_response()
}

/// `PATCH {path}` handler.
async fn patch_settings(
    State(state): State<ServiceState>,
    headers: HeaderMap,
    Json(body): Json<PatchSettingsReq>,
) -> Response {
    if let Err(e) = check_admin(&state, &headers).await {
        return e.into_response();
    }
    patch_settings_handler(Json(body)).await.into_response()
}

/// To verify the token and check the administrator role.
async fn check_admin(state: &ServiceState, headers: &HeaderMap) -> Result<(), ErrResp> {
    let token = match headers.get(header::AUTHORIZATION) {
        None => return Err(ErrResp::ErrParam(Some("missing token".to_string()))),
        Some(token) => token.clone(),
    };
    let resp = state
        .client
        .request(reqwest::Method::GET, state.auth_uri.as_str())
        .headers(http_headers())
        .header(reqwest::header::AUTHORIZATION, token)
        .send()
        .await
        .map_err(|e| ErrResp::ErrIntMsg(Some(format!("auth error: {}", e))))?;
    match resp.status() {
        reqwest::StatusCode::OK => (),
        reqwest::StatusCode::UNAUTHORIZED => return Err(ErrResp::ErrAuth(None)),
        status => {
            let e = format!("auth error with status code: {}", status);
            return Err(ErrResp::ErrIntMsg(Some(e)));
        }
    }
    let body = resp
        .bytes()
        .await
        .map_err(|e| ErrResp::ErrIntMsg(Some(format!("read auth body error: {}", e))))?;
    let info = serde_json::from_slice::<TokenInfo>(&body)
        .map_err(|e| ErrResp::ErrIntMsg(Some(format!("parse auth body error: {}", e))))?;
    match Role::is_role(&info.data.roles, Role::ADMIN) {
        false => Err(ErrResp::ErrPerm(None)),
        true => Ok(()),
    }
}

/// To check if spans are exported.
fn is_enabled() -> bool {
    STATE.get().is_some_and(|state| state.enabled)
}

/// To sample the trace ID with the ratio in the same way as `TraceIdRatioBased`.
fn ratio_sampled(trace_id: TraceId, ratio: f64) -> bool {
    if ratio >= 1.0 {
        return true;
    }
    let upper_bound = (ratio.max(0.0) * (1u64 << 63) as f64) as u64;
    let bytes = trace_id.to_bytes();
    let mut low = [0u8; 8];
    low.copy_from_slice(&bytes[8..16]);
    (u64::from_be_bytes(low) >> 1) < upper_bound
}

/// To parse the sampling ratio.
fn parse_ratio(value: &str) -> Result<f64, String> {
    match value.parse::<f64>() {
        Ok(v) if (0.0..=1.0).contains(&v) => Ok(v),
        _ => Err("must be 0.0 to 1.0".to_string()),
    }
}

/// To use the valid ratio or the default value.
fn valid_ratio(value: Option<f64>, default: f64) -> f64 {
    match value {
        Some(v) if (0.0..=1.0).contains(&v) => v,
        _ => default,
    }
}
