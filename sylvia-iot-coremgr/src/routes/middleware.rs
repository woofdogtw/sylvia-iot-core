//! Provides the operation log middleware by sending requests to the data channel.

use std::{
    collections::HashMap,
    net::SocketAddr,
    task::{Context, Poll},
};

use axum::{
    body::{self, Body, HttpBody},
    extract::{ConnectInfo, Request},
    http::{Method, header},
    response::{IntoResponse, Response},
};
use futures::future::BoxFuture;
use jiff::Timestamp;
use reqwest;
use serde::{self, Deserialize};
use serde_json::{Map, Value};
use tower::{Layer, Service};

use general_mq::{MsgProps, Queue, queue::GmqQueue};
use sylvia_iot_corelib::{err::ErrResp, http as sylvia_http, strings, telemetry};

use super::BODY_LIMIT;
use crate::libs::mq::msg::{self, Message as _};

#[derive(Clone)]
pub struct GetTokenInfoData {
    pub token: String,
    pub user_id: String,
    pub account: String,
    pub roles: HashMap<String, bool>,
    pub name: String,
    pub client_id: String,
    pub scopes: Vec<String>,
}

#[derive(Clone)]
pub struct LogService {
    client: reqwest::Client,
    auth_uri: String,
    queue: Option<Queue>,
}

#[derive(Clone)]
pub struct LogMiddleware<S> {
    client: reqwest::Client,
    auth_uri: String,
    queue: Option<Queue>,
    service: S,
}

/// The user/client information of the token.
#[derive(Deserialize)]
struct GetTokenInfo {
    data: GetTokenInfoDataInner,
}

#[derive(Deserialize)]
struct GetTokenInfoDataInner {
    #[serde(rename = "userId")]
    user_id: String,
    #[serde(rename = "account")]
    _account: String,
    #[serde(rename = "roles")]
    _roles: HashMap<String, bool>,
    #[serde(rename = "name")]
    _name: String,
    #[serde(rename = "clientId")]
    client_id: String,
    #[serde(rename = "scopes")]
    _scopes: Vec<String>,
}

/// The error response body.
#[derive(Deserialize)]
struct ErrBody {
    code: String,
    message: Option<String>,
}

const DATA_ID_RAND_LEN: usize = 12;
/// The maximum size of error response bodies to read the code and the message.
const ERR_BODY_LIMIT: usize = 64 * 1024;

impl LogService {
    pub fn new(client: reqwest::Client, auth_uri: String, queue: Option<Queue>) -> Self {
        LogService {
            client,
            auth_uri,
            queue,
        }
    }
}

impl<S> Layer<S> for LogService {
    type Service = LogMiddleware<S>;

    fn layer(&self, inner: S) -> Self::Service {
        LogMiddleware {
            client: self.client.clone(),
            auth_uri: self.auth_uri.clone(),
            queue: self.queue.clone(),
            service: inner,
        }
    }
}

impl<S> Service<Request> for LogMiddleware<S>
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
        let client = self.client.clone();
        let auth_uri = self.auth_uri.clone();
        let method = req.method().clone();
        let queue = match method {
            Method::DELETE | Method::PATCH | Method::POST | Method::PUT => self.queue.clone(),
            _ => None,
        };

        Box::pin(async move {
            // Only log for DELETE/PATCH/POST/PUT methods.
            let q = match queue.as_ref() {
                None => {
                    let res = svc.call(req).await?;
                    return Ok(res);
                }
                Some(q) => q,
            };

            let req_time = Timestamp::now();

            // Collect body (and generate a new stream) and information for logging the operation.
            let source_ip = match req.extensions().get::<ConnectInfo<SocketAddr>>() {
                None => "".to_string(),
                Some(info) => info.0.to_string(),
            };
            let method = req.method().to_string();
            let path = req.uri().to_string();
            let auth_token = match sylvia_http::parse_header_auth(&req) {
                Err(_) => None,
                Ok(token) => token,
            };
            let (parts, body) = req.into_parts();
            let body_bytes = match body::to_bytes(body, BODY_LIMIT).await {
                Err(e) => {
                    let e = format!("convert body error: {}", e);
                    return Ok(ErrResp::ErrParam(Some(e)).into_response());
                }
                Ok(body_bytes) => body_bytes,
            };
            let log_body = match serde_json::from_slice::<Map<String, Value>>(&body_bytes) {
                Err(_) => None,
                Ok(mut body) => {
                    // Remove secret contents.
                    if let Some(data) = body.get_mut("data") {
                        if let Some(data) = data.as_object_mut() {
                            if data.contains_key("password") {
                                data.insert("password".to_string(), Value::String("".to_string()));
                            }
                        }
                    }
                    Some(body)
                }
            };
            let req = Request::from_parts(parts, Body::from(body_bytes));

            // Do the request.
            let res = svc.call(req).await?;

            // Send log.
            let auth_token = match auth_token.as_ref() {
                None => return Ok(res),
                Some(auth_token) => auth_token,
            };
            let token_info = match get_token(client, auth_token.as_str(), auth_uri.as_str()).await {
                Err(_) => return Ok(res),
                Ok(token_info) => token_info,
            };
            let (res, err_code, err_message) = match res.status().is_success() {
                false => read_err_body(res).await,
                true => (res, None, None),
            };
            let res_time = Timestamp::now();
            let msg = msg::DataMsg {
                kind: Some(msg::DataKind::Operation(msg::DataOperation {
                    data_id: strings::random_id(&req_time, DATA_ID_RAND_LEN),
                    req_time: req_time.as_millisecond(),
                    res_time: res_time.as_millisecond(),
                    latency_ms: res_time.as_millisecond() - req_time.as_millisecond(),
                    status: res.status().as_u16() as i32,
                    source_ip,
                    method: method.to_string(),
                    path,
                    body: log_body.as_ref().map(msg::json_to_bytes),
                    user_id: token_info.data.user_id,
                    client_id: token_info.data.client_id,
                    err_code,
                    err_message,
                })),
            };
            let props = MsgProps::new()
                .content_type(Some(msg::PROTOBUF))
                .headers(telemetry::mq_headers());
            let _ = q.send_msg(msg.encode_to_vec(), props).await;
            Ok(res)
        })
    }
}

async fn get_token(
    client: reqwest::Client,
    auth_token: &str,
    auth_uri: &str,
) -> Result<GetTokenInfo, String> {
    let token_req = match client
        .request(reqwest::Method::GET, auth_uri)
        .headers(telemetry::http_headers())
        .header(reqwest::header::AUTHORIZATION, auth_token)
        .build()
    {
        Err(e) => return Err(format!("request auth error: {}", e)),
        Ok(req) => req,
    };
    let resp = match client.execute(token_req).await {
        Err(e) => return Err(format!("auth error: {}", e)),
        Ok(resp) => match resp.status() {
            reqwest::StatusCode::UNAUTHORIZED => return Err("unauthorized".to_string()),
            reqwest::StatusCode::OK => resp,
            _ => return Err(format!("auth error with status code: {}", resp.status())),
        },
    };
    match resp.json::<GetTokenInfo>().await {
        Err(e) => Err(format!("read auth body error: {}", e)),
        Ok(info) => Ok(info),
    }
}

/// To read the code and the message of the error response body, and rebuild the response with the
/// same body. Bodies with unknown or larger than [`ERR_BODY_LIMIT`] sizes are not read.
async fn read_err_body(res: Response) -> (Response, Option<String>, Option<String>) {
    let size = res.body().size_hint().exact().or_else(|| {
        res.headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
    });
    if !size.is_some_and(|size| size <= ERR_BODY_LIMIT as u64) {
        return (res, None, None);
    }
    let (parts, body) = res.into_parts();
    let bytes = match body::to_bytes(body, ERR_BODY_LIMIT).await {
        Err(_) => return (Response::from_parts(parts, Body::empty()), None, None),
        Ok(bytes) => bytes,
    };
    let (code, message) = match serde_json::from_slice::<ErrBody>(&bytes) {
        Err(_) => (None, None),
        Ok(body) => (Some(body.code), body.message),
    };
    (
        Response::from_parts(parts, Body::from(bytes)),
        code,
        message,
    )
}
