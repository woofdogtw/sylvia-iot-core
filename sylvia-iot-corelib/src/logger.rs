//! To configure the logger and the tracing subscriber.

use std::{
    env, fmt,
    io::Write,
    net::SocketAddr,
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
};

use axum::{
    extract::{ConnectInfo, Request},
    http::Uri,
    response::Response,
};
use clap::{Arg, ArgMatches, Command};
use futures::future::BoxFuture;
use jiff::Timestamp;
use opentelemetry::trace::TraceContextExt;
use serde::{Deserialize, Serialize};
use tower::{Layer, Service};
use tracing::{
    Dispatch, Event, Instrument, Metadata, Span, Subscriber,
    dispatcher::WeakDispatch,
    error,
    field::{Field, Visit},
    info, span, warn,
};
use tracing_log::NormalizeEvent;
use tracing_subscriber::{
    EnvFilter, Layer as SubscriberLayer,
    fmt::MakeWriter,
    layer::{Context as LayerContext, SubscriberExt},
    registry::LookupSpan,
    reload,
    util::SubscriberInitExt,
};

use crate::{strings, telemetry};

/// Logger configuration object.
#[derive(Default, Deserialize)]
pub struct Config {
    /// Log level. Can be `off`, `error`, `warn`, `info`, `debug`.
    ///
    /// Default is `info`.
    pub level: Option<String>,
    /// Log style. Can be `json`, `log4j`.
    ///
    /// Default is `json`.
    pub style: Option<String>,
    /// Log filter in the `EnvFilter` syntax such as `info,sylvia_iot_broker::libs::mq=debug`. This
    /// replaces `level`, and logs of third-party crates are also printed if they match.
    pub filter: Option<String>,
}

#[derive(Clone)]
pub struct LoggerLayer;

#[derive(Clone)]
pub struct LoggerMiddleware<S> {
    service: S,
}

/// The layer that writes log lines.
struct LogLayer<W> {
    json: bool,
    make_writer: W,
    /// The dispatch to get the OpenTelemetry context of spans.
    dispatch: OnceLock<WeakDispatch>,
}

/// To collect the fields of an event.
#[derive(Default)]
struct FieldVisitor {
    message: String,
    fields: Vec<(String, String)>,
}

/// Normal log information.
#[derive(Serialize)]
struct JsonMsg<'a> {
    ts: String,
    level: String,
    module: String,
    msg: String,
    #[serde(rename = "traceId", skip_serializing_if = "Option::is_none")]
    trace_id: Option<&'a str>,
    #[serde(rename = "spanId", skip_serializing_if = "Option::is_none")]
    span_id: Option<&'a str>,
}

/// HTTP log information.
#[derive(Serialize)]
struct JsonHttpMsg<'a> {
    ts: String,
    level: String,
    remote: &'a str,
    status: &'a str,
    method: &'a str,
    url: &'a str,
    #[serde(rename = "latencyMs")]
    latency_ms: i64,
    #[serde(rename = "traceId", skip_serializing_if = "Option::is_none")]
    trace_id: Option<&'a str>,
    #[serde(rename = "spanId", skip_serializing_if = "Option::is_none")]
    span_id: Option<&'a str>,
}

pub const SYLVIA_IOT_LOGGER_NAME: &'static str = module_path!();

pub const LEVEL_OFF: &'static str = "off";
pub const LEVEL_ERROR: &'static str = "error";
pub const LEVEL_WARN: &'static str = "warn";
pub const LEVEL_INFO: &'static str = "info";
pub const LEVEL_DEBUG: &'static str = "debug";

pub const STYLE_JSON: &'static str = "json";
pub const STYLE_LOG4J: &'static str = "log4j";

pub const DEF_LEVEL: &'static str = LEVEL_INFO;
pub const DEF_STYLE: &'static str = STYLE_JSON;

pub const FILTER_ONLY: [&'static str; 2] = [OAUTH2_PATH, "/api/"];

/// The path of OAuth2 APIs. The query values of these APIs are not logged because they may contain
/// secrets such as the session ID and the authorization code.
const OAUTH2_PATH: &'static str = "/oauth2/";

/// To print logs of third-party crates. This is enabled when the filter is configured.
static THIRD_PARTY: AtomicBool = AtomicBool::new(false);

impl LoggerLayer {
    pub fn new() -> Self {
        LoggerLayer {}
    }
}

impl<S> Layer<S> for LoggerLayer {
    type Service = LoggerMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        LoggerMiddleware { service: inner }
    }
}

impl<S> Service<Request> for LoggerMiddleware<S>
where
    S: Service<Request, Response = Response> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(cx)
    }

    fn call(&mut self, req: Request) -> Self::Future {
        let mut svc = self.service.clone();
        let span =
            telemetry::http_server_span(req.method().as_str(), req.uri().path(), req.headers());

        Box::pin(
            async move {
                let start_time = Timestamp::now().as_millisecond();
                let remote = match req.extensions().get::<ConnectInfo<SocketAddr>>() {
                    None => "".to_string(),
                    Some(info) => info.0.to_string(),
                };
                let method = req.method().clone();
                let uri = log_uri(req.uri());

                let res = svc.call(req).await?;

                let latency = Timestamp::now().as_millisecond() - start_time;
                let status = res.status().as_u16();
                Span::current().record("http.response.status_code", status);

                if FILTER_ONLY.iter().any(|filter| uri.contains(filter)) {
                    match status {
                        500.. => error!(%remote, status, latency, %uri, %method),
                        400..500 => warn!(%remote, status, latency, %uri, %method),
                        _ => info!(%remote, status, latency, %uri, %method),
                    }
                }
                Ok(res)
            }
            .instrument(span),
        )
    }
}

impl<S, W> SubscriberLayer<S> for LogLayer<W>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    W: for<'w> MakeWriter<'w> + 'static,
{
    fn on_register_dispatch(&self, subscriber: &Dispatch) {
        let _ = self.dispatch.set(subscriber.downgrade());
    }

    fn on_event(&self, event: &Event<'_>, ctx: LayerContext<'_, S>) {
        let span_id = ctx.event_span(event).map(|span| span.id());
        let ids = match (span_id, self.dispatch.get().and_then(|d| d.upgrade())) {
            (Some(id), Some(dispatch)) => trace_ids(&id, &dispatch),
            _ => None,
        };
        if let Some(line) = self.format(event, ids) {
            let _ = self.make_writer.make_writer().write_all(line.as_bytes());
        }
    }
}

impl<W> LogLayer<W> {
    /// To format the event with the trace ID and the span ID.
    fn format(&self, event: &Event<'_>, ids: Option<(String, String)>) -> Option<String> {
        let normalized = event.normalized_metadata();
        let meta = normalized.as_ref().unwrap_or(event.metadata());
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        let (trace_id, span_id) = match ids.as_ref() {
            None => (None, None),
            Some((trace_id, span_id)) => (Some(trace_id.as_str()), Some(span_id.as_str())),
        };
        let ts = strings::time_str(&Timestamp::now());
        let level = meta.level();

        let line = if meta.target() == SYLVIA_IOT_LOGGER_NAME && visitor.message.len() == 0 {
            let remote = visitor.field("remote");
            let status = visitor.field("status");
            let method = visitor.field("method");
            let url = visitor.field("uri");
            let latency_ms = visitor.field("latency").parse::<i64>().unwrap_or(-1);
            match self.json {
                false => {
                    let mut line = format!(
                        "{} {} [{}] {} {} {} ({} ms)",
                        ts, level, remote, status, method, url, latency_ms
                    );
                    if let Some(trace_id) = trace_id {
                        line.push_str(format!(" trace={}", trace_id).as_str());
                    }
                    line
                }
                true => {
                    let msg = JsonHttpMsg {
                        ts,
                        level: level.as_str().to_lowercase(),
                        remote,
                        status,
                        method,
                        url,
                        latency_ms,
                        trace_id,
                        span_id,
                    };
                    serde_json::to_string(&msg).ok()?
                }
            }
        } else {
            let module = match module_name(meta) {
                None => return None,
                Some(module) => module,
            };
            let msg = visitor.message();
            match self.json {
                false => {
                    let mut line = format!("{} {} [{}] {}", ts, level, module, msg.escape_debug());
                    if let Some(trace_id) = trace_id {
                        line.push_str(format!(" trace={}", trace_id).as_str());
                    }
                    line
                }
                true => {
                    let msg = JsonMsg {
                        ts,
                        level: level.as_str().to_lowercase(),
                        module,
                        msg,
                        trace_id,
                        span_id,
                    };
                    serde_json::to_string(&msg).ok()?
                }
            }
        };
        Some(line + "\n")
    }
}

impl FieldVisitor {
    /// To get the value of the field.
    fn field(&self, name: &str) -> &str {
        self.fields
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .unwrap_or("")
    }

    /// To get the message followed by other fields.
    fn message(&self) -> String {
        let mut msg = self.message.clone();
        for (key, value) in self.fields.iter() {
            if key.starts_with("log.") {
                continue;
            }
            if msg.len() > 0 {
                msg.push(' ');
            }
            msg.push_str(format!("{}={}", key, value).as_str());
        }
        msg
    }
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "message" => self.message = value.to_string(),
            name => self.fields.push((name.to_string(), value.to_string())),
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        match field.name() {
            "message" => self.message = format!("{:?}", value),
            name => self.fields.push((name.to_string(), format!("{:?}", value))),
        }
    }
}

/// To initialize the logger and the tracing subscriber with configurations. Spans are exported if
/// the telemetry endpoint is set, and `client` is used to export spans if it is set.
pub fn init(
    proj_name: &str,
    conf: &Config,
    telemetry_conf: &telemetry::Config,
    client: Option<reqwest::Client>,
) {
    let conf = apply_default(&conf);
    let style = match conf.style.as_ref() {
        None => DEF_STYLE,
        Some(v) => v.as_str(),
    };
    let log_filter = match conf.filter.as_ref() {
        Some(filter) => {
            THIRD_PARTY.store(true, Ordering::Relaxed);
            filter.clone()
        }
        None => match conf.level.as_ref() {
            None => DEF_LEVEL.to_string(),
            Some(level) => level.clone(),
        },
    };
    let filter = match EnvFilter::try_new(log_filter.as_str()) {
        Err(e) => {
            eprintln!("log filter {} error: {}", log_filter, e);
            EnvFilter::new(DEF_LEVEL)
        }
        Ok(filter) => filter,
    };
    let (filter_layer, handle) = reload::Layer::new(filter);
    let set_filter = Box::new(move |filter: &str| {
        let filter = EnvFilter::try_new(filter).map_err(|e| e.to_string())?;
        handle.reload(filter).map_err(|e| e.to_string())?;
        THIRD_PARTY.store(true, Ordering::Relaxed);
        Ok(())
    });
    let fmt_layer = fmt_layer(style, std::io::stdout);
    let otel_layer = telemetry::init(
        proj_name,
        telemetry_conf,
        client,
        log_filter.as_str(),
        set_filter,
    );
    if let Err(e) = tracing_subscriber::registry()
        .with(filter_layer)
        .with(fmt_layer)
        .with(otel_layer)
        .try_init()
    {
        eprintln!("init logger error: {}", e);
    }
}

/// To create the layer that formats logs in the style (`json` or `log4j`) and writes to the writer.
pub fn fmt_layer<S, W>(style: &str, make_writer: W) -> impl SubscriberLayer<S>
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    W: for<'w> MakeWriter<'w> + 'static,
{
    LogLayer {
        json: style != STYLE_LOG4J,
        make_writer,
        dispatch: OnceLock::new(),
    }
}

/// To register Clap arguments.
pub fn reg_args(cmd: Command) -> Command {
    cmd.arg(
        Arg::new("log.level")
            .long("log.level")
            .help("log level")
            .num_args(1)
            .value_parser([LEVEL_OFF, LEVEL_ERROR, LEVEL_WARN, LEVEL_INFO, LEVEL_DEBUG]),
    )
    .arg(
        Arg::new("log.style")
            .long("log.style")
            .help("log style")
            .num_args(1)
            .value_parser([STYLE_JSON, STYLE_LOG4J]),
    )
    .arg(
        Arg::new("log.filter")
            .long("log.filter")
            .help("log filter such as info,sylvia_iot_broker::libs::mq=debug")
            .num_args(1),
    )
}

/// To read input arguments from command-line arguments and environment variables.
///
/// This function will call [`apply_default()`] to fill missing values so you do not need call it
/// again.
pub fn read_args(args: &ArgMatches) -> Config {
    apply_default(&Config {
        level: match args.get_one::<String>("log.level") {
            None => match env::var("LOG_LEVEL") {
                Err(_) => None,
                Ok(v) => match v.as_str() {
                    "off" => Some("off".to_string()),
                    "error" => Some("error".to_string()),
                    "warn" => Some("warn".to_string()),
                    "info" => Some("info".to_string()),
                    "debug" => Some("debug".to_string()),
                    _ => None,
                },
            },
            Some(v) => Some(v.clone()),
        },
        style: match args.get_one::<String>("log.style") {
            None => match env::var("LOG_STYLE") {
                Err(_) => None,
                Ok(v) => match v.as_str() {
                    STYLE_JSON => Some(STYLE_JSON.to_string()),
                    STYLE_LOG4J => Some(STYLE_LOG4J.to_string()),
                    _ => None,
                },
            },
            Some(v) => Some(v.clone()),
        },
        filter: match args.get_one::<String>("log.filter") {
            None => env::var("LOG_FILTER").ok(),
            Some(v) => Some(v.clone()),
        },
    })
}

/// Fill missing configuration with default values.
pub fn apply_default(config: &Config) -> Config {
    Config {
        level: match config.level.as_ref() {
            None => Some(DEF_LEVEL.to_string()),
            Some(v) => match v.as_str() {
                "off" => Some("off".to_string()),
                "error" => Some("error".to_string()),
                "warn" => Some("warn".to_string()),
                "info" => Some("info".to_string()),
                "debug" => Some("debug".to_string()),
                _ => Some(DEF_LEVEL.to_string()),
            },
        },
        style: match config.style.as_ref() {
            None => Some(DEF_STYLE.to_string()),
            Some(v) => match v.as_str() {
                STYLE_LOG4J => Some(STYLE_LOG4J.to_string()),
                _ => Some(STYLE_JSON.to_string()),
            },
        },
        filter: config.filter.clone().filter(|v| v.len() > 0),
    }
}

/// To get the trace ID and the span ID of the span.
fn trace_ids(id: &span::Id, dispatch: &Dispatch) -> Option<(String, String)> {
    let cx = tracing_opentelemetry::get_otel_context(id, dispatch)?;
    let span = cx.span();
    let sc = span.span_context();
    match sc.is_valid() {
        false => None,
        true => Some((sc.trace_id().to_string(), sc.span_id().to_string())),
    }
}

/// To filter framework crates and get the module name for printing logs.
fn module_name(meta: &Metadata<'_>) -> Option<String> {
    let module = meta.module_path().unwrap_or(meta.target());
    // Sylvia-IoT crates may be built from crates.io (absolute registry paths), so use the crate
    // name instead of the file path to tell them from framework crates.
    let krate = module.split("::").next().unwrap_or(module);
    let is_sylvia =
        krate.starts_with("sylvia_iot_") || krate.eq("general_mq") || krate.eq("sylvia_router");
    match meta.file() {
        None => Some(module.to_string()),
        Some(file) => {
            let third_party = THIRD_PARTY.load(Ordering::Relaxed);
            match is_sylvia || third_party || !Path::new(file).is_absolute() {
                false => None,
                true => {
                    // Shorten registry paths to `{crate}-{version}/src/...`.
                    let file = match file.find("/registry/src/") {
                        None => file,
                        Some(i) => file[i..].splitn(5, '/').last().unwrap_or(file),
                    };
                    match meta.line() {
                        None => Some(file.to_string()),
                        Some(line) => Some(format!("{}:{}", file, line)),
                    }
                }
            }
        }
    }
}

/// To get the URI for logging. Only the query keys are kept for OAuth2 APIs.
fn log_uri(uri: &Uri) -> String {
    let path = uri.path();
    match uri.query() {
        Some(query) if path.contains(OAUTH2_PATH) => {
            let keys: Vec<&str> = query
                .split('&')
                .filter_map(|pair| match pair.split('=').next() {
                    Some(key) if key.len() > 0 => Some(key),
                    _ => None,
                })
                .collect();
            format!("{}?{}", path, keys.join("&"))
        }
        _ => uri.to_string(),
    }
}
