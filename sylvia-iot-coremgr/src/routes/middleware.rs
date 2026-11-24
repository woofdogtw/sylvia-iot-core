//! Provides the operation log middleware by sending requests to the data channel.

use std::{
    collections::HashMap,
    net::SocketAddr,
    task::{Context, Poll},
};

use axum::{
    body::{self, Body},
    extract::{ConnectInfo, Request},
    http::Method,
    response::{IntoResponse, Response},
};
use futures::future::BoxFuture;
use jiff::Timestamp;
use reqwest;
use serde::{self, Deserialize, Serialize};
use serde_json::{Map, Value};
use tower::{Layer, Service};

use general_mq::{Queue, queue::GmqQueue};
use sylvia_iot_corelib::{err::ErrResp, http as sylvia_http, strings, timestamp};

use super::BODY_LIMIT;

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

/// The data is borrowed because it is only serialized.
#[derive(Serialize)]
struct SendDataMsg<'a> {
    kind: &'static str,
    data: SendDataKind<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum SendDataKind<'a> {
    Operation {
        #[serde(rename = "dataId")]
        data_id: String,
        #[serde(rename = "reqTime", serialize_with = "timestamp::serialize")]
        req_time: Timestamp,
        #[serde(rename = "resTime", serialize_with = "timestamp::serialize")]
        res_time: Timestamp,
        #[serde(rename = "latencyMs")]
        latency_ms: i64,
        status: isize,
        #[serde(rename = "sourceIp")]
        source_ip: &'a str,
        method: &'a str,
        path: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        body: Option<&'a Map<String, Value>>,
        #[serde(rename = "userId")]
        user_id: &'a str,
        #[serde(rename = "clientId")]
        client_id: &'a str,
        #[serde(rename = "errCode", skip_serializing_if = "Option::is_none")]
        err_code: Option<&'a str>,
        #[serde(rename = "errMessage", skip_serializing_if = "Option::is_none")]
        err_message: Option<&'a str>,
    },
}

struct DataMsgKind;

const DATA_ID_RAND_LEN: usize = 12;

impl DataMsgKind {
    const OPERATION: &'static str = "operation";
}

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
            let (err_code, err_message) = match res.status().is_success() {
                false => {
                    // TODO: extract (code, message) pair of response body.
                    (None, None)
                }
                true => (None, None),
            };

            // Send log.
            let auth_token = match auth_token.as_ref() {
                None => return Ok(res),
                Some(auth_token) => auth_token,
            };
            let token_info = match get_token(client, auth_token.as_str(), auth_uri.as_str()).await {
                Err(_) => return Ok(res),
                Ok(token_info) => token_info,
            };
            let res_time = Timestamp::now();
            let msg = SendDataMsg {
                kind: DataMsgKind::OPERATION,
                data: SendDataKind::Operation {
                    data_id: strings::random_id(&req_time, DATA_ID_RAND_LEN),
                    req_time,
                    res_time,
                    latency_ms: res_time.as_millisecond() - req_time.as_millisecond(),
                    status: res.status().as_u16() as isize,
                    source_ip: source_ip.as_str(),
                    method: method.as_str(),
                    path: path.as_str(),
                    body: log_body.as_ref(),
                    user_id: token_info.data.user_id.as_str(),
                    client_id: token_info.data.client_id.as_str(),
                    err_code,
                    err_message,
                },
            };
            if let Ok(payload) = serde_json::to_vec(&msg) {
                let _ = q.send_msg(payload).await;
            }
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
