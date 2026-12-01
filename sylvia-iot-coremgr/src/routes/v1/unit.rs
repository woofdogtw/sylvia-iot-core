use std::error::Error as StdError;

use axum::{
    Router,
    body::Body,
    extract::{Path, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing,
};
use bytes::{Bytes, BytesMut};
use csv::WriterBuilder;
use futures_util::StreamExt;
use reqwest::{self, Method};
use serde::Deserialize;
use serde_json::Deserializer;
use tracing::error;
use url::Url;

use sylvia_iot_corelib::{err::ErrResp, telemetry};

use super::{
    super::{AmqpState, MqttState, State as AppState},
    ListResp, api_bridge, check_unit_owner, get_stream_resp, get_unit_inner, list_api_bridge,
    response,
};
use crate::libs::mq::{self, QueueType, emqx, rabbitmq};

#[derive(Deserialize)]
struct UnitIdPath {
    unit_id: String,
}

#[derive(Deserialize)]
struct InviteIdPath {
    unit_id: String,
    invite_id: String,
}

#[derive(Deserialize)]
struct MemberIdPath {
    unit_id: String,
    user_id: String,
}

#[derive(Deserialize)]
struct UserIdPath {
    user_id: String,
}

#[derive(Deserialize)]
struct Application {
    code: String,
    #[serde(rename = "hostUri")]
    host_uri: String,
}

#[derive(Deserialize)]
struct Network {
    code: String,
    #[serde(rename = "hostUri")]
    host_uri: String,
}

const CSV_FIELDS: &'static [u8] =
    b"\xEF\xBB\xBFunitId,code,createdAt,modifiedAt,ownerId,memberIds,name,info\n";

pub fn new_service(scope_path: &str, state: &AppState) -> Router {
    Router::new().nest(
        scope_path,
        Router::new()
            .route("/", routing::post(post_unit))
            .route("/count", routing::get(get_unit_count))
            .route("/list", routing::get(get_unit_list))
            .route(
                "/{unit_id}",
                routing::get(get_unit).patch(patch_unit).delete(delete_unit),
            )
            .route("/join", routing::post(post_unit_join))
            .route(
                "/member/{user_id}",
                routing::delete(delete_unit_member_user),
            )
            .route("/{unit_id}/invite", routing::post(post_unit_invite))
            .route("/{unit_id}/invite/list", routing::get(get_unit_invite_list))
            .route(
                "/{unit_id}/invite/{invite_id}",
                routing::delete(delete_unit_invite),
            )
            .route(
                "/{unit_id}/member/{user_id}",
                routing::delete(delete_unit_member),
            )
            .with_state(state.clone()),
    )
}

/// Deletes all units owned by the user, including their resources in the broker and the message
/// brokers, and removes the user from members of other units.
pub(super) async fn delete_user_units(
    fn_name: &str,
    state: &AppState,
    token: &HeaderValue,
    user_id: &str,
) -> Result<(), Response> {
    let client = state.client.clone();
    let query = match serde_urlencoded::to_string([("owner", user_id)]) {
        Err(e) => {
            let e = format!("encode query error: {}", e);
            error!("[{}] {}", fn_name, e);
            return Err(ErrResp::ErrRsc(Some(e)).into_response());
        }
        Ok(query) => query,
    };
    let uri = format!(
        "{}/api/v1/unit/list?limit=0&format=array&{}",
        state.broker_base, query
    );
    let units = match get_stream_resp(fn_name, token, &client, uri.as_str())
        .await?
        .json::<Vec<response::Unit>>()
        .await
    {
        Err(e) => {
            let e = format!("wrong response of unit list: {}", e);
            error!("[{}] {}", fn_name, e);
            return Err(ErrResp::ErrIntMsg(Some(e)).into_response());
        }
        Ok(units) => units,
    };
    for unit in units.iter() {
        let unit_id = unit.unit_id.as_str();
        let unit_code = unit.code.as_str();
        delete_application_resources(fn_name, token, state, unit_id, unit_code).await?;
        delete_network_resources(fn_name, token, state, unit_id, unit_code).await?;
    }

    let uri = format!("{}/api/v1/unit/user/{}", state.broker_base, user_id);
    let resp = match client
        .request(Method::DELETE, uri)
        .headers(telemetry::http_headers())
        .header(reqwest::header::AUTHORIZATION, token)
        .send()
        .await
    {
        Err(e) => {
            let e = format!("execute request error: {}", e);
            error!("[{}] {}", fn_name, e);
            return Err(ErrResp::ErrIntMsg(Some(e)).into_response());
        }
        Ok(resp) => resp,
    };
    if resp.status() != StatusCode::NO_CONTENT {
        let e = format!("delete user units error: {}", resp.status());
        error!("[{}] {}", fn_name, e);
        return Err(ErrResp::ErrIntMsg(Some(e)).into_response());
    }

    // Remove the user from members of other units.
    let uri = format!("{}/api/v1/unit/member/{}", state.broker_base, user_id);
    let resp = match client
        .request(Method::DELETE, uri)
        .headers(telemetry::http_headers())
        .header(reqwest::header::AUTHORIZATION, token)
        .send()
        .await
    {
        Err(e) => {
            let e = format!("execute request error: {}", e);
            error!("[{}] {}", fn_name, e);
            return Err(ErrResp::ErrIntMsg(Some(e)).into_response());
        }
        Ok(resp) => resp,
    };
    if resp.status() != StatusCode::NO_CONTENT {
        let e = format!("delete user memberships error: {}", resp.status());
        error!("[{}] {}", fn_name, e);
        return Err(ErrResp::ErrIntMsg(Some(e)).into_response());
    }
    Ok(())
}

/// `POST /{base}/api/v1/unit`
async fn post_unit(state: State<AppState>, req: Request) -> impl IntoResponse {
    const FN_NAME: &'static str = "post_unit";
    let api_path = format!("{}/api/v1/unit", state.broker_base);
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `GET /{base}/api/v1/unit/count`
async fn get_unit_count(state: State<AppState>, req: Request) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_unit_count";
    let api_path = format!("{}/api/v1/unit/count", state.broker_base.as_str());
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `GET /{base}/api/v1/unit/list`
async fn get_unit_list(state: State<AppState>, req: Request) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_unit_list";
    let api_path = format!("{}/api/v1/unit/list", state.broker_base.as_str());
    let api_path = api_path.as_str();
    let client = state.client.clone();

    let (api_resp, resp_builder) =
        match list_api_bridge(FN_NAME, &client, req, api_path, false, "unit").await {
            ListResp::Axum(resp) => return resp,
            ListResp::ArrayStream(api_resp, resp_builder) => (api_resp, resp_builder),
        };

    let mut resp_stream = api_resp.bytes_stream();
    let body = Body::from_stream(async_stream::stream! {
        yield Ok(Bytes::from(CSV_FIELDS));

        let mut buffer = BytesMut::new();
        while let Some(body) = resp_stream.next().await {
            match body {
                Err(e) => {
                    error!("[{}] get body error: {}", FN_NAME, e);
                    let err: Box<dyn StdError + Send + Sync> = Box::new(e);
                    yield Err(err);
                    break;
                }
                Ok(body) => buffer.extend_from_slice(&body[..]),
            }

            let mut json_stream = Deserializer::from_slice(&buffer[..]).into_iter::<response::Unit>();
            let mut index = 0;
            let mut finish = false;
            loop {
                if let Some(Ok(mut v)) = json_stream.next() {
                    if let Ok(member_ids_str) = serde_json::to_string(&v.member_ids) {
                        v.member_ids_str = Some(member_ids_str);
                    }
                    if let Ok(info_str) = serde_json::to_string(&v.info) {
                        v.info_str = Some(info_str);
                    }
                    let mut writer = WriterBuilder::new().has_headers(false).from_writer(vec![]);
                    if let Err(e) = writer.serialize(v) {
                        let err: Box<dyn StdError + Send + Sync> = Box::new(e);
                        yield Err(err);
                        finish = true;
                        break;
                    }
                    match writer.into_inner() {
                        Err(e) => {
                            let err: Box<dyn StdError + Send + Sync> = Box::new(e);
                            yield Err(err);
                            finish = true;
                            break;
                        }
                        Ok(row) => yield Ok(Bytes::copy_from_slice(row.as_slice())),
                    }
                    continue;
                }
                let offset = json_stream.byte_offset();
                if buffer.len() <= index + offset {
                    index = buffer.len();
                    break;
                }
                match buffer[index+offset] {
                    b'[' | b',' => {
                        index += offset + 1;
                        if buffer.len() <= index {
                            break;
                        }
                        json_stream =
                            Deserializer::from_slice(&buffer[index..])
                                .into_iter::<response::Unit>();
                    }
                    b']' => {
                        finish = true;
                        break;
                    }
                    _ => break,
                }
            }
            if finish {
                break;
            }
            buffer = buffer.split_off(index);
        }
    });
    match resp_builder.body(body) {
        Err(e) => ErrResp::ErrRsc(Some(e.to_string())).into_response(),
        Ok(resp) => resp,
    }
}

/// `GET /{base}/api/v1/unit/{unitId}`
async fn get_unit(
    state: State<AppState>,
    Path(param): Path<UnitIdPath>,
    req: Request,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_unit";
    let api_path = format!("{}/api/v1/unit/{}", state.broker_base, param.unit_id);
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `PATCH /{base}/api/v1/unit/{unitId}`
async fn patch_unit(
    state: State<AppState>,
    Path(param): Path<UnitIdPath>,
    req: Request,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "patch_unit";
    let api_path = format!("{}/api/v1/unit/{}", state.broker_base, param.unit_id);
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `DELETE /{base}/api/v1/unit/{unitId}`
async fn delete_unit(
    state: State<AppState>,
    Path(param): Path<UnitIdPath>,
    req: Request,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "delete_unit";
    let api_path = format!("{}/api/v1/unit/{}", state.broker_base, param.unit_id);
    let client = state.client.clone();

    // Delete all underlaying broker resources before deleting the unit.
    let token = match req.headers().get(header::AUTHORIZATION) {
        None => {
            let msg = "missing Authorization".to_string();
            return ErrResp::ErrParam(Some(msg)).into_response();
        }
        Some(value) => value.clone(),
    };
    let unit = match get_unit_inner(
        FN_NAME,
        &client,
        state.broker_base.as_str(),
        param.unit_id.as_str(),
        &token,
    )
    .await
    {
        Err(e) => return e,
        Ok(unit) => unit,
    };
    // Only the unit owner can clear message broker resources. The broker decides the response of
    // other users.
    let is_owner = match check_unit_owner(FN_NAME, &state, &token, unit.as_ref()).await {
        Err(e) => return e,
        Ok(is_owner) => is_owner,
    };
    if let (Some(unit), true) = (unit, is_owner) {
        let unit_id = param.unit_id.as_str();
        let unit_code = unit.code.as_str();
        if let Err(e) =
            delete_application_resources(FN_NAME, &token, &state, unit_id, unit_code).await
        {
            return e;
        }
        if let Err(e) = delete_network_resources(FN_NAME, &token, &state, unit_id, unit_code).await
        {
            return e;
        }
    }

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `POST /{base}/api/v1/unit/join`
async fn post_unit_join(state: State<AppState>, req: Request) -> impl IntoResponse {
    const FN_NAME: &'static str = "post_unit_join";
    let api_path = format!("{}/api/v1/unit/join", state.broker_base);
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `DELETE /{base}/api/v1/unit/member/{userId}`
async fn delete_unit_member_user(
    state: State<AppState>,
    Path(param): Path<UserIdPath>,
    req: Request,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "delete_unit_member_user";
    let api_path = format!("{}/api/v1/unit/member/{}", state.broker_base, param.user_id);
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `POST /{base}/api/v1/unit/{unitId}/invite`
async fn post_unit_invite(
    state: State<AppState>,
    Path(param): Path<UnitIdPath>,
    req: Request,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "post_unit_invite";
    let api_path = format!("{}/api/v1/unit/{}/invite", state.broker_base, param.unit_id);
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `GET /{base}/api/v1/unit/{unitId}/invite/list`
async fn get_unit_invite_list(
    state: State<AppState>,
    Path(param): Path<UnitIdPath>,
    req: Request,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_unit_invite_list";
    let api_path = format!(
        "{}/api/v1/unit/{}/invite/list",
        state.broker_base, param.unit_id
    );
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `DELETE /{base}/api/v1/unit/{unitId}/invite/{inviteId}`
async fn delete_unit_invite(
    state: State<AppState>,
    Path(param): Path<InviteIdPath>,
    req: Request,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "delete_unit_invite";
    let api_path = format!(
        "{}/api/v1/unit/{}/invite/{}",
        state.broker_base, param.unit_id, param.invite_id
    );
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

/// `DELETE /{base}/api/v1/unit/{unitId}/member/{userId}`
async fn delete_unit_member(
    state: State<AppState>,
    Path(param): Path<MemberIdPath>,
    req: Request,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "delete_unit_member";
    let api_path = format!(
        "{}/api/v1/unit/{}/member/{}",
        state.broker_base, param.unit_id, param.user_id
    );
    let client = state.client.clone();

    api_bridge(FN_NAME, &client, req, api_path.as_str()).await
}

async fn delete_application_resources(
    fn_name: &str,
    token: &HeaderValue,
    state: &AppState,
    unit_id: &str,
    unit_code: &str,
) -> Result<(), Response> {
    // Get application from stream and delete broker resources.
    let client = state.client.clone();
    let uri = format!(
        "{}/api/v1/application/list?limit=0&format=array&unit={}",
        state.broker_base.as_str(),
        unit_id
    );

    let mut buffer = BytesMut::new();
    let mut stream = get_stream_resp(fn_name, token, &client, uri.as_str())
        .await?
        .bytes_stream();
    while let Some(body) = stream.next().await {
        match body {
            Err(e) => {
                let msg = format!("get application body error: {}", e);
                error!("[{}] {}", fn_name, msg);
                return Err(ErrResp::ErrIntMsg(Some(msg)).into_response());
            }
            Ok(body) => buffer.extend_from_slice(&body[..]),
        }

        let mut json_stream = Deserializer::from_slice(&buffer[..]).into_iter::<Application>();
        let mut index = 0;
        let mut finish = false;
        loop {
            if let Some(Ok(v)) = json_stream.next() {
                if v.host_uri.starts_with("amqp") {
                    match &state.amqp {
                        AmqpState::RabbitMq(opts) => {
                            let host = match Url::parse(v.host_uri.as_str()) {
                                Err(e) => {
                                    let msg = format!("{} is not valid URI: {}", v.host_uri, e);
                                    error!("[{}] {}", fn_name, msg);
                                    return Err(ErrResp::ErrUnknown(Some(msg)).into_response());
                                }
                                Ok(url) => match url.host_str() {
                                    None => {
                                        let msg = format!("{} is not valid URI", v.host_uri);
                                        error!("[{}] {}", fn_name, msg);
                                        return Err(ErrResp::ErrUnknown(Some(msg)).into_response());
                                    }
                                    Some(host) => host.to_string(),
                                },
                            };
                            let username =
                                mq::to_username(QueueType::Application, unit_code, v.code.as_str());
                            if let Err(e) = rabbitmq::delete_user(
                                &client,
                                opts,
                                host.as_str(),
                                username.as_str(),
                            )
                            .await
                            {
                                let msg = format!("delete RabbitMQ user {} error: {}", username, e);
                                error!("[{}] {}", fn_name, msg);
                                return Err(ErrResp::ErrIntMsg(Some(msg)).into_response());
                            }
                        }
                    }
                } else if v.host_uri.starts_with("mqtt") {
                    match &state.mqtt {
                        MqttState::Emqx(opts) => {
                            let host = match Url::parse(v.host_uri.as_str()) {
                                Err(e) => {
                                    let msg = format!("{} is not valid URI: {}", v.host_uri, e);
                                    error!("[{}] {}", fn_name, msg);
                                    return Err(ErrResp::ErrUnknown(Some(msg)).into_response());
                                }
                                Ok(url) => match url.host_str() {
                                    None => {
                                        let msg = format!("{} is not valid URI", v.host_uri);
                                        error!("[{}] {}", fn_name, msg);
                                        return Err(ErrResp::ErrUnknown(Some(msg)).into_response());
                                    }
                                    Some(host) => host.to_string(),
                                },
                            };
                            let username =
                                mq::to_username(QueueType::Application, unit_code, v.code.as_str());
                            if let Err(e) =
                                emqx::delete_user(&client, opts, host.as_str(), username.as_str())
                                    .await
                            {
                                let msg = format!("delete EMQX user {} error: {}", username, e);
                                error!("[{}] {}", fn_name, msg);
                                return Err(ErrResp::ErrIntMsg(Some(msg)).into_response());
                            }
                        }
                        MqttState::Rumqttd => {}
                    }
                }
            }
            let offset = json_stream.byte_offset();
            if buffer.len() <= index + offset {
                index = buffer.len();
                break;
            }
            match buffer[index + offset] {
                b'[' | b',' => {
                    index += offset + 1;
                    if buffer.len() <= index {
                        break;
                    }
                    json_stream =
                        Deserializer::from_slice(&buffer[index..]).into_iter::<Application>();
                }
                b']' => {
                    finish = true;
                    break;
                }
                _ => break,
            }
        }
        if finish {
            break;
        }
        buffer = buffer.split_off(index);
    }

    Ok(())
}

async fn delete_network_resources(
    fn_name: &str,
    token: &HeaderValue,
    state: &AppState,
    unit_id: &str,
    unit_code: &str,
) -> Result<(), Response> {
    // Get network from stream and delete broker resources.
    let client = state.client.clone();
    let uri = format!(
        "{}/api/v1/network/list?limit=0&format=array&unit={}",
        state.broker_base.as_str(),
        unit_id
    );

    let mut buffer = BytesMut::new();
    let mut stream = get_stream_resp(fn_name, token, &client, uri.as_str())
        .await?
        .bytes_stream();
    while let Some(body) = stream.next().await {
        match body {
            Err(e) => {
                let msg = format!("get network body error: {}", e);
                error!("[{}] {}", fn_name, msg);
                return Err(ErrResp::ErrIntMsg(Some(msg)).into_response());
            }
            Ok(body) => buffer.extend_from_slice(&body[..]),
        }

        let mut json_stream = Deserializer::from_slice(&buffer[..]).into_iter::<Network>();
        let mut index = 0;
        let mut finish = false;
        loop {
            if let Some(Ok(v)) = json_stream.next() {
                if v.host_uri.starts_with("amqp") {
                    match &state.amqp {
                        AmqpState::RabbitMq(opts) => {
                            let host = match Url::parse(v.host_uri.as_str()) {
                                Err(e) => {
                                    let msg = format!("{} is not valid URI: {}", v.host_uri, e);
                                    error!("[{}] {}", fn_name, msg);
                                    return Err(ErrResp::ErrUnknown(Some(msg)).into_response());
                                }
                                Ok(url) => match url.host_str() {
                                    None => {
                                        let msg = format!("{} is not valid URI", v.host_uri);
                                        error!("[{}] {}", fn_name, msg);
                                        return Err(ErrResp::ErrUnknown(Some(msg)).into_response());
                                    }
                                    Some(host) => host.to_string(),
                                },
                            };
                            let username =
                                mq::to_username(QueueType::Network, unit_code, v.code.as_str());
                            if let Err(e) = rabbitmq::delete_user(
                                &client,
                                opts,
                                host.as_str(),
                                username.as_str(),
                            )
                            .await
                            {
                                let msg = format!("delete RabbitMQ user {} error: {}", username, e);
                                error!("[{}] {}", fn_name, msg);
                                return Err(ErrResp::ErrIntMsg(Some(msg)).into_response());
                            }
                        }
                    }
                } else if v.host_uri.starts_with("mqtt") {
                    match &state.mqtt {
                        MqttState::Emqx(opts) => {
                            let host = match Url::parse(v.host_uri.as_str()) {
                                Err(e) => {
                                    let msg = format!("{} is not valid URI: {}", v.host_uri, e);
                                    error!("[{}] {}", fn_name, msg);
                                    return Err(ErrResp::ErrUnknown(Some(msg)).into_response());
                                }
                                Ok(url) => match url.host_str() {
                                    None => {
                                        let msg = format!("{} is not valid URI", v.host_uri);
                                        error!("[{}] {}", fn_name, msg);
                                        return Err(ErrResp::ErrUnknown(Some(msg)).into_response());
                                    }
                                    Some(host) => host.to_string(),
                                },
                            };
                            let username =
                                mq::to_username(QueueType::Network, unit_code, v.code.as_str());
                            if let Err(e) =
                                emqx::delete_user(&client, opts, host.as_str(), username.as_str())
                                    .await
                            {
                                let msg = format!("delete EMQX user {} error: {}", username, e);
                                error!("[{}] {}", fn_name, msg);
                                return Err(ErrResp::ErrIntMsg(Some(msg)).into_response());
                            }
                        }
                        MqttState::Rumqttd => {}
                    }
                }
            }
            let offset = json_stream.byte_offset();
            if buffer.len() <= index + offset {
                index = buffer.len();
                break;
            }
            match buffer[index + offset] {
                b'[' | b',' => {
                    index += offset + 1;
                    if buffer.len() <= index {
                        break;
                    }
                    json_stream = Deserializer::from_slice(&buffer[index..]).into_iter::<Network>();
                }
                b']' => {
                    finish = true;
                    break;
                }
                _ => break,
            }
        }
        if finish {
            break;
        }
        buffer = buffer.split_off(index);
    }

    Ok(())
}
