use std::{collections::HashMap, sync::Arc, time::Duration};

use async_trait::async_trait;
use axum::http::{HeaderValue, Method, StatusCode, header};
use base64::{Engine, engine::general_purpose};
use hex;
use jiff::Timestamp;
use laboratory::{SpecContext, expect};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::{runtime::Runtime, time};

use general_mq::{
    AmqpConnection, AmqpConnectionOptions, AmqpQueue, AmqpQueueOptions, MqttConnection,
    MqttConnectionOptions, MqttQueue, MqttQueueOptions,
    connection::{GmqConnection, Status as ConnStatus},
    queue::{GmqQueue, Message, MessageHandler, Status as QueueStatus},
};
use sylvia_iot_broker::libs::mq::MAX_DATA_MSG_SIZE;
use sylvia_iot_broker::models::{Model, device, network};
use sylvia_iot_corelib::{constants::ContentType, err, msg::Format, timestamp};
use sylvia_iot_coremgr::{
    libs::{
        config::MqHost,
        mq::{self, QueueType, emqx, rabbitmq, to_username},
    },
    routes,
};

use crate::{WAIT_COUNT, WAIT_TICK, routes::libs::new_test_server};

use super::{
    super::{
        TestState,
        libs::{
            ApiError, TOKEN_MANAGER, TOKEN_MEMBER, TOKEN_OWNER, create_device, create_unit,
            test_invalid_param, test_invalid_token, test_list,
        },
    },
    STATE, Stats, remove_network, remove_unit,
};

struct TestDummyHandler;

#[async_trait]
impl MessageHandler for TestDummyHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, _msg: Box<dyn Message>) {}
}

#[derive(Serialize)]
struct PostNetwork {
    data: PostNetworkData,
}

#[derive(Serialize)]
struct PostNetworkData {
    code: String,
    #[serde(rename = "unitId")]
    unit_id: Option<String>,
    #[serde(rename = "hostUri")]
    host_uri: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    info: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ttl: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    length: Option<usize>,
}

#[derive(Serialize)]
struct PatchNetwork {
    data: PatchNetworkData,
}

#[derive(Serialize)]
struct PatchNetworkData {
    #[serde(rename = "hostUri", skip_serializing_if = "Option::is_none")]
    host_uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    info: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ttl: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    length: Option<usize>,
    password: Option<String>,
}

#[derive(Serialize)]
struct PostNetworkUlDataBody {
    data: PostNetworkUlData,
}

#[derive(Serialize)]
pub struct PostNetworkUlData {
    #[serde(rename = "deviceId")]
    pub device_id: String,
    pub payload: String,
}

#[derive(Deserialize)]
struct PostNetworkRes {
    data: PostNetworkResData,
}

#[derive(Deserialize)]
struct PostNetworkResData {
    #[serde(rename = "networkId")]
    network_id: String,
    password: String,
}

#[derive(Deserialize)]
struct GetNetworkRes {
    data: GetNetworkResData,
}

#[derive(Deserialize)]
struct GetNetworkResData {
    #[serde(rename = "networkId")]
    network_id: String,
    code: String,
    #[serde(rename = "unitId")]
    unit_id: Option<String>,
    #[serde(rename = "unitCode")]
    _unit_code: Option<String>,
    #[serde(rename = "createdAt")]
    created_at: String,
    #[serde(rename = "modifiedAt")]
    modified_at: String,
    #[serde(rename = "hostUri")]
    host_uri: String,
    format: String,
    name: String,
    info: Map<String, Value>,
    ttl: Option<usize>,
    length: Option<usize>,
}

#[derive(Deserialize)]
struct GetNetworkStatsRes {
    data: GetNetworkStatsResData,
}

#[derive(Deserialize)]
struct GetNetworkStatsResData {
    dldata: Stats,
    ctrl: Stats,
}

const UNIT_OWNER: &'static str = "manager";
const UNIT_CODE: &'static str = "manager";
const NET_CODE: &'static str = "manager";
const NET2_CODE: &'static str = "manager2";
const NETP_CODE: &'static str = "public";
const NETP2_CODE: &'static str = "public2";

pub fn after_each_fn(state: &mut HashMap<&'static str, TestState>) -> () {
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let client = state.client.as_ref().unwrap();
    let mq_opts = state.mq_opts.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    runtime.block_on(async {
        if let Err(e) = remove_unit(client, UNIT_CODE).await {
            println!("remove unit error: {}", e);
        }
        for code in [NETP_CODE, NETP2_CODE] {
            let cond = network::QueryCond {
                unit_id: Some(None),
                code: Some(code),
                ..Default::default()
            };
            match broker_db.network().get(&cond).await {
                Err(e) => println!("get public network {} error: {}", code, e),
                Ok(None) => (),
                Ok(Some(network)) => {
                    if let Err(e) = remove_network(client, network.network_id.as_str()).await {
                        println!("remove public network {} error: {}", code, e);
                    }
                }
            }
        }
        let cond = device::QueryCond {
            unit_id: Some(UNIT_CODE),
            ..Default::default()
        };
        if let Err(e) = broker_db.device().del(&cond).await {
            println!("remove device error: {}", e);
        }

        let nets = vec![NET_CODE, NET2_CODE];
        for net in nets {
            let username = mq::to_username(QueueType::Network, UNIT_CODE, net);
            let username = username.as_str();
            let q_type = QueueType::Network;
            let _ = rabbitmq::delete_user(client, &mq_opts.0, host, username).await;
            let _ = rabbitmq::delete_vhost(client, &mq_opts.0, host, username).await;
            if state.rumqttd_handles.is_none() {
                let _ = emqx::delete_user(client, &mq_opts.1, host, username).await;
                let _ = emqx::delete_acl(client, &mq_opts.1, host, username).await;
                let _ =
                    emqx::delete_topic_metrics(client, &mq_opts.1, host, q_type, username).await;
            }
        }
        let nets = vec![NETP_CODE, NETP2_CODE];
        for net in nets {
            let username = mq::to_username(QueueType::Network, "", net);
            let username = username.as_str();
            let q_type = QueueType::Network;
            let _ = rabbitmq::delete_user(client, &mq_opts.0, host, username).await;
            let _ = rabbitmq::delete_vhost(client, &mq_opts.0, host, username).await;
            if state.rumqttd_handles.is_none() {
                let _ = emqx::delete_user(client, &mq_opts.1, host, username).await;
                let _ = emqx::delete_acl(client, &mq_opts.1, host, username).await;
                let _ =
                    emqx::delete_topic_metrics(client, &mq_opts.1, host, q_type, username).await;
            }
        }
    })
}

pub fn get_count(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(
        runtime,
        &routes_state,
        Method::GET,
        "/coremgr/api/v1/network/count",
    )
}

pub fn get_list(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_list(
        runtime,
        routes_state,
        "/coremgr/api/v1/network/list",
        TOKEN_MANAGER,
        "networkId,code,unitId,unitCode,createdAt,modifiedAt,hostUri,format,name,info",
    )
}

pub fn post(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let client = state.client.as_ref().unwrap();
    let mq_opts = state.mq_opts.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }

    let mut info = Map::<String, Value>::new();
    info.insert("info".to_string(), Value::String("value".to_string()));
    let mut param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: Some(info),
            ttl: Some(1000),
            length: Some(2),
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;

    param.data.code = NET2_CODE.to_string();
    param.data.host_uri = match state.rumqttd_handles.is_some() {
        false => format!("mqtt://{}", host),
        true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
    };
    param.data.info = None;
    param.data.format = Some("protobuf".to_string());
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET2_CODE).await
    })?;
    let cond = network::QueryCond {
        network_id: Some(info.network_id.as_str()),
        ..Default::default()
    };
    match runtime.block_on(async { broker_db.network().get(&cond).await }) {
        Err(e) => return Err(format!("get network error: {}", e)),
        Ok(None) => return Err("network not found".to_string()),
        Ok(Some(item)) => expect(item.format).to_equal(Format::Protobuf)?,
    }

    param.data.unit_id = None;
    param.data.code = NETP_CODE.to_string();
    param.data.host_uri = format!("amqp://{}", host);
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), "", NETP_CODE).await
    })?;

    param.data.code = NETP2_CODE.to_string();
    param.data.host_uri = match state.rumqttd_handles.is_some() {
        false => format!("mqtt://{}", host),
        true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), "", NETP2_CODE).await
    })?;

    runtime.block_on(async {
        let mut found_uldata = false;
        let mut found_dldata_result = false;
        let mut found_uldata_public = false;
        let mut found_dldata_result_public = false;
        for _ in 0..WAIT_COUNT {
            let username = mq::to_username(QueueType::Network, UNIT_CODE, NET_CODE);
            let username = username.as_str();
            if !found_uldata {
                if let Ok(stats) =
                    rabbitmq::stats(client, &mq_opts.0, host, username, "uldata").await
                {
                    if stats.consumers >= 1 {
                        found_uldata = true
                    }
                }
            }
            if !found_dldata_result {
                if let Ok(stats) =
                    rabbitmq::stats(client, &mq_opts.0, host, username, "dldata-result").await
                {
                    if stats.consumers >= 1 {
                        found_dldata_result = true
                    }
                }
            }
            let username = mq::to_username(QueueType::Network, "", NETP_CODE);
            let username = username.as_str();
            if !found_uldata_public {
                if let Ok(stats) =
                    rabbitmq::stats(client, &mq_opts.0, host, username, "uldata").await
                {
                    if stats.consumers >= 1 {
                        found_uldata_public = true
                    }
                }
            }
            if !found_dldata_result_public {
                if let Ok(stats) =
                    rabbitmq::stats(client, &mq_opts.0, host, username, "dldata-result").await
                {
                    if stats.consumers >= 1 {
                        found_dldata_result_public = true
                    }
                }
            }
            if found_uldata
                && found_dldata_result
                && found_uldata_public
                && found_dldata_result_public
            {
                return Ok(());
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        Err("broker does not consume network uldata or dldata-result".to_string())
    })?;

    create_network_dup(runtime, routes_state, &param)
}

pub fn post_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }

    let server = new_test_server(routes_state)?;

    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: match state.rumqttd_handles.is_some() {
                false => format!("mqtt://{}", host),
                true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
            },
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let req = server.post("/coremgr/api/v1/network").json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .add_header(
            header::CONTENT_TYPE,
            HeaderValue::from_str(ContentType::JSON).unwrap(),
        )
        .bytes("{".into());
    test_invalid_param(runtime, req, "err_param")?;

    let param = PostNetwork {
        data: PostNetworkData {
            code: "code+".to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: match state.rumqttd_handles.is_some() {
                false => format!("mqtt://{}", host),
                true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
            },
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some("".to_string()),
            host_uri: match state.rumqttd_handles.is_some() {
                false => format!("mqtt://{}", host),
                true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
            },
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("://{}", host),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: "mqtt://".to_string(),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: "mqtt://".to_string(),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MEMBER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_broker_unit_not_exist")?;

    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: None,
            host_uri: "mqtt://".to_string(),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MEMBER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    Ok(())
}

pub fn get(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }

    let mut param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: Some(1000),
            length: Some(2),
        },
    };
    test_get(runtime, routes_state, &param)?;

    param.data.code = NET2_CODE.to_string();
    param.data.host_uri = match state.rumqttd_handles.is_some() {
        false => format!("mqtt://{}", host),
        true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
    };
    test_get(runtime, routes_state, &param)?;

    Ok(())
}

pub fn get_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let server = new_test_server(routes_state)?;

    let req = server.get("/coremgr/api/v1/network/test");
    test_invalid_param(runtime, req, "err_param")?;

    let req = server.get("/coremgr/api/v1/network/test").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
    );
    test_invalid_param(runtime, req, "err_not_found")
}

/// Test PATCH API with the following steps:
/// 1. create MQTT network.
/// 2. update to AMQP with TTL/length.
/// 3. update password and TTL/length to zero.
/// 4. update name.
/// 5. update to MQTT.
/// 6. update password.
pub fn patch(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }

    // Step 1.
    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: match state.rumqttd_handles.is_some() {
                false => format!("mqtt://{}", host),
                true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
            },
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;
    let network_id = info.network_id.as_str();

    // Step 2.
    let mut info = Map::<String, Value>::new();
    info.insert("info".to_string(), Value::String("value".to_string()));
    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: Some(format!("amqp://{}", host)),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: Some(info),
            ttl: Some(1000),
            length: Some(2),
            password: Some("password2".to_string()),
        },
    };
    test_patch(
        runtime,
        routes_state,
        &param,
        network_id,
        UNIT_CODE,
        NET_CODE,
    )?;

    // Step 3.
    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: None,
            name: None,
            info: None,
            ttl: Some(0),
            length: Some(0),
            password: Some("password3".to_string()),
        },
    };
    test_patch(
        runtime,
        routes_state,
        &param,
        network_id,
        UNIT_CODE,
        NET_CODE,
    )?;

    // Step 4.
    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: None,
            name: Some("changed name".to_string()),
            info: None,
            ttl: None,
            length: None,
            password: None,
        },
    };
    test_patch(
        runtime,
        routes_state,
        &param,
        network_id,
        UNIT_CODE,
        NET_CODE,
    )?;

    // Step 4-1.
    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: Some("protobuf".to_string()),
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: None,
        },
    };
    test_patch(
        runtime,
        routes_state,
        &param,
        network_id,
        UNIT_CODE,
        NET_CODE,
    )?;

    // Step 5.
    runtime.block_on(async {
        time::sleep(Duration::from_secs(30)).await;
    });
    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: Some(match state.rumqttd_handles.is_some() {
                false => format!("mqtt://{}", host),
                true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
            }),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: Some("password".to_string()),
        },
    };
    test_patch(
        runtime,
        routes_state,
        &param,
        network_id,
        UNIT_CODE,
        NET_CODE,
    )?;

    // Step 6.
    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: Some("password2".to_string()),
        },
    };
    test_patch(
        runtime,
        routes_state,
        &param,
        network_id,
        UNIT_CODE,
        NET_CODE,
    )
}

pub fn patch_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    let server = new_test_server(routes_state)?;

    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: None,
        },
    };
    let req = server.patch("/coremgr/api/v1/network/test").json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: None,
        },
    };
    let req = server
        .patch("/coremgr/api/v1/network/test")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: None,
            name: Some("name".to_string()),
            info: None,
            ttl: None,
            length: None,
            password: None,
        },
    };
    let req = server
        .patch("/coremgr/api/v1/network/test")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_not_found")?;

    // Create unit and network.
    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }
    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: match state.rumqttd_handles.is_some() {
                false => format!("mqtt://{}", host),
                true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
            },
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;
    let network_id = info.network_id.as_str();

    // The broker rejects the empty `info` key after the resources of the new host are created.
    let mut bad_info = Map::<String, Value>::new();
    bad_info.insert("".to_string(), Value::String("value".to_string()));
    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: Some(format!("amqp://{}", host)),
            format: None,
            name: None,
            info: Some(bad_info),
            ttl: None,
            length: None,
            password: Some("password".to_string()),
        },
    };
    let req = server
        .patch(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: Some(format!("amqp://{}", host)),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: None,
        },
    };
    let req = server
        .patch(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: Some(format!("amqp://{}", host)),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: Some("".to_string()),
        },
    };
    let req = server
        .patch(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: Some("".to_string()),
        },
    };
    let req = server
        .patch(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: Some(format!("://{}", host)),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: Some("test".to_string()),
        },
    };
    let req = server
        .patch(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    let param = PatchNetwork {
        data: PatchNetworkData {
            host_uri: Some("mqtt://".to_string()),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: Some("test".to_string()),
        },
    };
    let req = server
        .patch(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_param")?;

    Ok(())
}

pub fn delete(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;
    let is_rumqttd = state.rumqttd_handles.is_some();

    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }

    let mut param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;
    let network_id = info.network_id.as_str();
    test_delete(
        runtime,
        routes_state,
        network_id,
        param.data.host_uri.as_str(),
        UNIT_CODE,
        NET_CODE,
        is_rumqttd,
    )?;

    param.data.host_uri = match state.rumqttd_handles.is_some() {
        false => format!("mqtt://{}", host),
        true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;
    let network_id = info.network_id.as_str();
    test_delete(
        runtime,
        routes_state,
        network_id,
        param.data.host_uri.as_str(),
        UNIT_CODE,
        NET_CODE,
        is_rumqttd,
    )
}

pub fn delete_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let server = new_test_server(routes_state)?;

    let req = server.delete("/coremgr/api/v1/network/test");
    test_invalid_param(runtime, req, "err_param")?;

    let req = server.delete("/coremgr/api/v1/network/test").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
    );
    test_invalid_param(runtime, req, "err_not_found")
}

pub fn stats(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let client = state.client.as_ref().unwrap();
    let mq_opts = state.mq_opts.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;
    let is_rumqttd = state.rumqttd_handles.is_some();

    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }

    let mut param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;
    let network_id = info.network_id.as_str();
    let username = mq::to_username(QueueType::Network, UNIT_CODE, NET_CODE);
    let username = username.as_str();
    let payload = general_purpose::STANDARD.encode("amqp");
    if let Err(e) = runtime.block_on(async {
        rabbitmq::publish_message(client, &mq_opts.0, host, username, "dldata", payload).await
    }) {
        return Err(format!("publish AMQP dldata payload error: {}", e));
    }
    let payload = general_purpose::STANDARD.encode("amqp2");
    if let Err(e) = runtime.block_on(async {
        rabbitmq::publish_message(client, &mq_opts.0, host, username, "ctrl", payload).await
    }) {
        return Err(format!("publish AMQP ctrl payload error: {}", e));
    }
    test_stats(runtime, routes_state, network_id, false)?;

    param.data.code = NET2_CODE.to_string();
    param.data.host_uri = match state.rumqttd_handles.is_some() {
        false => format!("mqtt://{}", host),
        true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET2_CODE).await
    })?;
    let network_id = info.network_id.as_str();
    if !is_rumqttd {
        let username = mq::to_username(QueueType::Network, UNIT_CODE, NET2_CODE);
        let username = username.as_str();
        let payload = general_purpose::STANDARD.encode("mqtt");
        if let Err(e) = runtime.block_on(async {
            emqx::publish_message(client, &mq_opts.1, host, username, "dldata", payload).await
        }) {
            return Err(format!("publish MQTT dldata payload error: {}", e));
        }
        let payload = general_purpose::STANDARD.encode("mqtt2");
        if let Err(e) = runtime.block_on(async {
            emqx::publish_message(client, &mq_opts.1, host, username, "ctrl", payload).await
        }) {
            return Err(format!("publish MQTT ctrl payload error: {}", e));
        }
    }
    test_stats(runtime, routes_state, network_id, is_rumqttd)
}

pub fn stats_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let server = new_test_server(routes_state)?;

    let req = server.get("/coremgr/api/v1/network/test/stats");
    test_invalid_param(runtime, req, "err_param")?;

    let req = server.get("/coremgr/api/v1/network/test/stats").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
    );
    test_invalid_param(runtime, req, "err_not_found")
}

pub fn uldata(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let client = state.client.as_ref().unwrap();
    let mq_opts = state.mq_opts.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;
    let device = "addr";
    let is_rumqttd = state.rumqttd_handles.is_some();

    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }
    match runtime.block_on(async {
        let device = create_device(UNIT_CODE, NET_CODE, device, false);
        broker_db.device().add(&device).await
    }) {
        Err(e) => return Err(format!("add device model info error: {}", e)),
        Ok(_) => (),
    }

    let username = mq::to_username(QueueType::Network, UNIT_CODE, NET_CODE);
    let username = username.as_str();
    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;
    let network_id = info.network_id.as_str();
    let body = PostNetworkUlDataBody {
        data: PostNetworkUlData {
            device_id: device.to_string(),
            payload: hex::encode("amqp"),
        },
    };
    test_uldata(runtime, routes_state, network_id, &body, false)?;
    runtime.block_on(async {
        for _ in 0..2 * WAIT_COUNT {
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
            match rabbitmq::stats(client, &mq_opts.0, host, username, "uldata").await {
                Err(e) => return Err(format!("get RabbitMQ stats error: {}", e)),
                Ok(stats) => {
                    if stats.messages > 0 || stats.publish_rate > 0.0 {
                        return Ok(());
                    }
                }
            }
        }
        Err("publish AMQP error".to_string())
    })?;

    let username = mq::to_username(QueueType::Network, UNIT_CODE, NET2_CODE);
    let username = username.as_str();
    let param = PostNetwork {
        data: PostNetworkData {
            code: NET2_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: match state.rumqttd_handles.is_some() {
                false => format!("mqtt://{}", host),
                true => format!("mqtt://{}:{}", host, crate::TEST_RUMQTTD_MQTT_PORT),
            },
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET2_CODE).await
    })?;
    let network_id = info.network_id.as_str();
    let body = PostNetworkUlDataBody {
        data: PostNetworkUlData {
            device_id: device.to_string(),
            payload: hex::encode("mqtt"),
        },
    };
    runtime.block_on(async { time::sleep(Duration::from_secs(2)).await });
    test_uldata(runtime, routes_state, network_id, &body, is_rumqttd)?;
    if is_rumqttd {
        return Ok(());
    }
    runtime.block_on(async {
        for _ in 0..2 * WAIT_COUNT {
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
            match emqx::stats(client, &mq_opts.1, host, username, "uldata").await {
                Err(e) => return Err(format!("get EMQX stats error: {}", e)),
                Ok(stats) => {
                    if stats.publish_rate > 0.0 {
                        return Ok(());
                    }
                }
            }
        }
        Err("publish MQTT error".to_string())
    })
}

pub fn uldata_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    let server = new_test_server(routes_state)?;

    let mut body = PostNetworkUlDataBody {
        data: PostNetworkUlData {
            device_id: "device".to_string(),
            payload: hex::encode("payload"),
        },
    };
    let req = server
        .post("/coremgr/api/v1/network/test/uldata")
        .json(&body);
    test_invalid_param(runtime, req, "err_param")?;

    let req = server
        .post("/coremgr/api/v1/network/test/uldata")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    test_invalid_param(runtime, req, "err_not_found")?;

    // Create unit, network, device and network.
    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }
    match runtime.block_on(async {
        let device = create_device(UNIT_CODE, NET_CODE, "addr", false);
        broker_db.device().add(&device).await
    }) {
        Err(e) => return Err(format!("add device model info error: {}", e)),
        Ok(_) => (),
    }
    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: Some(UNIT_CODE.to_string()),
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    runtime.block_on(async {
        let host = param.data.host_uri.as_str();
        check_queue(host, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;
    let network_id = info.network_id.as_str();

    body.data.device_id = "".to_string();
    let req = server
        .post(format!("/coremgr/api/v1/network/{}/uldata", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    test_invalid_param(runtime, req, "err_param")?;

    body.data.device_id = "device".to_string();
    body.data.payload = "payload".to_string();
    let req = server
        .post(format!("/coremgr/api/v1/network/{}/uldata", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    test_invalid_param(runtime, req, "err_param")?;

    // The data message exceeds the maximum size of the broker.
    body.data.device_id = "addr".to_string();
    body.data.payload = "00".repeat(MAX_DATA_MSG_SIZE / 2);
    let req = server
        .post(format!("/coremgr/api/v1/network/{}/uldata", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    test_invalid_param(runtime, req, "err_param")?;

    body.data.device_id = "test".to_string();
    body.data.payload = hex::encode("payload");
    let req = server
        .post(format!("/coremgr/api/v1/network/{}/uldata", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    test_invalid_param(runtime, req, "err_broker_device_not_exist")
}

/// Only the unit owner, admin and manager can create networks.
pub fn post_not_owner(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    match runtime.block_on(async {
        let mut unit = create_unit(UNIT_CODE, "owner");
        unit.member_ids.push("member".to_string());
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }

    let server = new_test_server(routes_state)?;
    // Use a host without message brokers. Creating resources before checking the owner responds
    // `err_int_msg` instead of `err_broker_not_unit_owner`.
    let mut param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: "amqp://127.0.0.2".to_string(),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
        },
    };
    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MEMBER).as_str()).unwrap(),
        )
        .json(&param);
    test_invalid_param(runtime, req, "err_broker_not_unit_owner")?;

    param.data.host_uri = format!("amqp://{}", host);
    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_OWNER).as_str()).unwrap(),
        )
        .json(&param);
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)
}

/// Only the unit owner, admin and manager can update networks.
pub fn patch_not_owner(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    match runtime.block_on(async {
        let mut unit = create_unit(UNIT_CODE, "owner");
        unit.member_ids.push("member".to_string());
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }
    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    let uri = format!("/coremgr/api/v1/network/{}", info.network_id);

    let server = new_test_server(routes_state)?;
    let body = PatchNetwork {
        data: PatchNetworkData {
            host_uri: None,
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
            password: Some("password".to_string()),
        },
    };
    let req = server
        .patch(uri.as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MEMBER).as_str()).unwrap(),
        )
        .json(&body);
    test_invalid_param(runtime, req, "err_broker_not_unit_owner")?;

    let req = server
        .patch(uri.as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_OWNER).as_str()).unwrap(),
        )
        .json(&body);
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;

    // Only admin and manager can manage public networks.
    let param = PostNetwork {
        data: PostNetworkData {
            code: NETP_CODE.to_string(),
            unit_id: None,
            host_uri: format!("amqp://{}", host),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    let uri = format!("/coremgr/api/v1/network/{}", info.network_id);

    let req = server
        .patch(uri.as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MEMBER).as_str()).unwrap(),
        )
        .json(&body);
    test_invalid_param(runtime, req, "err_not_found")?;

    let req = server
        .patch(uri.as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)
}

/// Non-owners cannot clear message broker resources with the DELETE API.
pub fn delete_not_owner(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    match runtime.block_on(async {
        let mut unit = create_unit(UNIT_CODE, "owner");
        unit.member_ids.push("member".to_string());
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }
    let param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    let uri = format!("/coremgr/api/v1/network/{}", info.network_id);
    let host_uri = param.data.host_uri.as_str();

    // The broker rejects members who are not the owner, and the resources must be kept.
    let server = new_test_server(routes_state)?;
    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MEMBER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;
    expect(resp.text().contains("err_broker_not_unit_owner")).to_equal(true)?;
    runtime.block_on(async {
        check_queue(host_uri, info.password.as_str(), UNIT_CODE, NET_CODE).await
    })?;

    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_OWNER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;

    // Only admin and manager can delete public networks.
    let param = PostNetwork {
        data: PostNetworkData {
            code: NETP_CODE.to_string(),
            unit_id: None,
            host_uri: format!("amqp://{}", host),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
        },
    };
    let info = create_network(runtime, routes_state, &param)?;
    let uri = format!("/coremgr/api/v1/network/{}", info.network_id);
    let host_uri = param.data.host_uri.as_str();

    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MEMBER).as_str()).unwrap(),
    );
    test_invalid_param(runtime, req, "err_not_found")?;
    runtime
        .block_on(async { check_queue(host_uri, info.password.as_str(), "", NETP_CODE).await })?;

    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)
}

/// Test `hostUri` with the `hosts` configurations.
pub fn hosts(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host = crate::TEST_MQ_HOST;

    match runtime.block_on(async {
        let unit = create_unit(UNIT_CODE, UNIT_OWNER);
        broker_db.unit().add(&unit).await
    }) {
        Err(e) => return Err(format!("add unit model info error: {}", e)),
        Ok(_) => (),
    }

    let mut hosts_state = routes_state.clone();
    hosts_state.mq_hosts.amqp = vec![
        MqHost {
            name: "local".to_string(),
            host: host.to_string(),
            external: "mq.example.com".to_string(),
            active: true,
        },
        MqHost {
            name: "inactive".to_string(),
            host: "127.0.0.1".to_string(),
            external: "inactive.example.com".to_string(),
            active: false,
        },
    ];
    let server = new_test_server(&hosts_state)?;
    let mut param = PostNetwork {
        data: PostNetworkData {
            code: NET_CODE.to_string(),
            unit_id: Some(UNIT_CODE.to_string()),
            host_uri: format!("amqp://{}", host),
            format: None,
            name: None,
            info: None,
            ttl: None,
            length: None,
        },
    };

    // Internal hosts and inactive hosts cannot be used.
    for host_uri in ["amqp://localhost", "amqp://inactive.example.com"] {
        param.data.host_uri = host_uri.to_string();
        let req = server
            .post("/coremgr/api/v1/network")
            .add_header(
                header::AUTHORIZATION,
                HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
            )
            .json(&param);
        test_invalid_param(runtime, req, "err_param")?;
    }

    // The external host (case insensitive) is transformed to the internal host.
    param.data.host_uri = "amqp://MQ.Example.com".to_string();
    let info = create_network(runtime, &hosts_state, &param)?;
    runtime.block_on(async {
        let host_uri = format!("amqp://{}", host);
        check_queue(
            host_uri.as_str(),
            info.password.as_str(),
            UNIT_CODE,
            NET_CODE,
        )
        .await
    })?;
    let uri = format!("/coremgr/api/v1/network/{}", info.network_id);
    expect(get_host_uri(runtime, &hosts_state, uri.as_str())?.as_str())
        .to_equal("amqp://mq.example.com")?;
    expect(get_host_uri(runtime, routes_state, uri.as_str())?.as_str())
        .to_equal("amqp://localhost")?;
    let req = server
        .get(format!("/coremgr/api/v1/network/list?unit={}", UNIT_CODE).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;
    let body: Value = match serde_json::from_str(resp.text().as_str()) {
        Err(e) => return Err(format!("unexpected list response: {}", e)),
        Ok(body) => body,
    };
    expect(body["data"][0]["hostUri"].as_str()).to_equal(Some("amqp://mq.example.com"))?;

    // Patching the same host does not change the host, even if the host is inactive.
    let mut body = PatchNetwork {
        data: PatchNetworkData {
            host_uri: Some("amqp://mq.example.com".to_string()),
            format: None,
            name: Some("name".to_string()),
            info: None,
            ttl: None,
            length: None,
            password: None,
        },
    };
    let req = server
        .patch(uri.as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;
    let mut inactive_state = hosts_state.clone();
    inactive_state.mq_hosts.amqp[0].active = false;
    let inactive_server = new_test_server(&inactive_state)?;
    let req = inactive_server
        .patch(uri.as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;

    // Cannot change to inactive or unavailable hosts.
    body.data.password = Some("password".to_string());
    for host_uri in ["amqp://inactive.example.com", "amqp://127.0.0.1"] {
        body.data.host_uri = Some(host_uri.to_string());
        let req = server
            .patch(uri.as_str())
            .add_header(
                header::AUTHORIZATION,
                HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
            )
            .json(&body);
        test_invalid_param(runtime, req, "err_param")?;
    }

    // The current host that is not in the hosts can be patched without changes.
    let mut other_state = routes_state.clone();
    other_state.mq_hosts.amqp = vec![hosts_state.mq_hosts.amqp[1].clone()];
    let other_server = new_test_server(&other_state)?;
    body.data.host_uri = Some(format!("amqp://{}", host));
    body.data.password = None;
    let req = other_server
        .patch(uri.as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&body);
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;
    expect(get_host_uri(runtime, &other_state, uri.as_str())?.as_str()).to_equal("amqp://localhost")
}

fn test_get(runtime: &Runtime, state: &routes::State, param: &PostNetwork) -> Result<(), String> {
    let start = timestamp::now_ms();
    let info = create_network(runtime, state, &param)?;
    let end = timestamp::now_ms();

    let server = new_test_server(state)?;

    let req = server
        .get(format!("/coremgr/api/v1/network/{}", info.network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::OK {
        return Err(format!(
            "API not 200, status: {}, body: {}",
            status,
            resp.text()
        ));
    }
    let body = resp.text();
    let body = match serde_json::from_str::<GetNetworkRes>(body.as_str()) {
        Err(e) => return Err(format!("unexpected response format: {}, body: {}", e, body)),
        Ok(body) => body.data,
    };
    match body.created_at.parse::<Timestamp>() {
        Err(e) => return Err(format!("invalid createdAt {}: {}", body.created_at, e)),
        Ok(created_at) => match expect(start.le(&created_at)).to_equal(true) {
            Err(_) => {
                let e = format!("start {} not less than createdAt {}", start, created_at);
                return Err(e);
            }
            Ok(_) => (),
        },
    }
    match body.created_at.parse::<Timestamp>() {
        Err(e) => return Err(format!("invalid createdAt {}: {}", body.created_at, e)),
        Ok(created_at) => match expect(end.ge(&created_at)).to_equal(true) {
            Err(_) => {
                let e = format!("end {} not greater than createdAt {}", end, created_at);
                return Err(e);
            }
            Ok(_) => (),
        },
    }
    match body.modified_at.parse::<Timestamp>() {
        Err(e) => return Err(format!("invalid modifiedAt {}: {}", body.modified_at, e)),
        Ok(modified_at) => match expect(start.le(&modified_at)).to_equal(true) {
            Err(_) => {
                let e = format!("start {} not less than modifiedAt {}", start, modified_at);
                return Err(e);
            }
            Ok(_) => (),
        },
    }
    match body.modified_at.parse::<Timestamp>() {
        Err(e) => return Err(format!("invalid modifiedAt {}: {}", body.modified_at, e)),
        Ok(modified_at) => match expect(end.ge(&modified_at)).to_equal(true) {
            Err(_) => {
                let e = format!("end {} not greater than modifiedAt {}", end, modified_at);
                return Err(e);
            }
            Ok(_) => (),
        },
    }
    expect(body.network_id.as_str()).to_equal(info.network_id.as_str())?;
    expect(body.code.as_str()).to_equal(param.data.code.as_str())?;
    expect(body.unit_id.as_ref()).to_equal(param.data.unit_id.as_ref())?;
    expect(body.host_uri.as_str()).to_equal(param.data.host_uri.as_str())?;
    if body.host_uri.starts_with("amqp") {
        match param.data.ttl {
            None => expect(body.ttl).to_equal(Some(0))?,
            _ => expect(body.ttl).to_equal(param.data.ttl)?,
        }
        match param.data.length {
            None => expect(body.length).to_equal(Some(0))?,
            _ => expect(body.length).to_equal(param.data.length)?,
        }
    } else if body.host_uri.starts_with("mqtt") {
        expect(body.ttl).to_equal(None)?;
        expect(body.length).to_equal(None)?;
    } else {
        return Err(format!("invalid hostUri: {}", body.host_uri));
    }

    Ok(())
}

fn test_patch(
    runtime: &Runtime,
    state: &routes::State,
    param: &PatchNetwork,
    network_id: &str,
    unit: &str,
    code: &str,
) -> Result<(), String> {
    let server = new_test_server(state)?;

    let req = server
        .patch(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(param);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        return Err(format!(
            "API not 204, status: {}, body: {}",
            status,
            resp.text()
        ));
    }

    let req = server
        .get(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::OK {
        return Err(format!(
            "API not 200, status: {}, body: {}",
            status,
            resp.text()
        ));
    }
    let body = resp.text();
    let body = match serde_json::from_str::<GetNetworkRes>(body.as_str()) {
        Err(e) => return Err(format!("unexpected response format: {}, body: {}", e, body)),
        Ok(body) => body.data,
    };
    if let Some(host_uri) = param.data.host_uri.as_ref() {
        expect(host_uri.as_str()).to_equal(body.host_uri.as_str())?;
        let password = match param.data.password.as_ref() {
            None => "",
            Some(password) => password.as_str(),
        };
        runtime.block_on(async { check_queue(host_uri.as_str(), password, unit, code).await })?;
    } else if let Some(password) = param.data.password.as_ref() {
        let host_uri = body.host_uri.as_str();
        runtime.block_on(async { check_queue(host_uri, password, unit, code).await })?;
    }
    if let Some(host_uri) = param.data.host_uri.as_ref() {
        expect(host_uri.as_str()).to_equal(body.host_uri.as_str())?;
    }
    if let Some(format) = param.data.format.as_ref() {
        expect(format.as_str()).to_equal(body.format.as_str())?;
    }
    if let Some(name) = param.data.name.as_ref() {
        expect(name.as_str()).to_equal(body.name.as_str())?;
    }
    if let Some(info) = param.data.info.as_ref() {
        expect(info).to_equal(&body.info)?;
    }
    if let Some(ttl) = param.data.ttl {
        if body.host_uri.starts_with("amqp") {
            expect(Some(ttl)).to_equal(body.ttl)?;
        } else if body.host_uri.starts_with("mqtt") {
            expect(body.ttl).to_equal(None)?;
        } else {
            return Err("not support scheme".to_string());
        }
    }
    if let Some(length) = param.data.length {
        if body.host_uri.starts_with("amqp") {
            expect(Some(length)).to_equal(body.length)?;
        } else if body.host_uri.starts_with("mqtt") {
            expect(body.length).to_equal(None)?;
        } else {
            return Err("not support scheme".to_string());
        }
    }
    Ok(())
}

fn test_delete(
    runtime: &Runtime,
    state: &routes::State,
    network_id: &str,
    host: &str,
    unit: &str,
    code: &str,
    is_rumqttd: bool,
) -> Result<(), String> {
    let server = new_test_server(state)?;

    let req = server
        .delete(format!("/coremgr/api/v1/network/{}", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        return Err(format!(
            "API not 204, status: {}, body: {}",
            status,
            resp.text()
        ));
    }

    runtime.block_on(async {
        let username = mq::to_username(QueueType::Network, unit, code);
        if host.starts_with("amqp") {
            let opts = AmqpConnectionOptions::new(format!("{}/{}", host, username));
            let mut conn = AmqpConnection::new(opts)?;
            if let Err(e) = conn.connect() {
                return Err(format!("connect AMQP broker error: {}", e));
            }
            for _ in 0..WAIT_COUNT {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                if conn.status() == ConnStatus::Connected {
                    let _ = conn.close().await;
                    return Err("should not connected to AMQP broker".to_string());
                }
            }
            let _ = conn.close().await;
            Ok(())
        } else if host.starts_with("mqtt") {
            if is_rumqttd {
                return Ok(());
            }
            let opts = MqttConnectionOptions::new(host.to_string());
            let mut conn = MqttConnection::new(opts)?;
            if let Err(e) = conn.connect() {
                return Err(format!("connect MQTT broker error: {}", e));
            }
            for _ in 0..WAIT_COUNT {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                if conn.status() == ConnStatus::Connected {
                    let _ = conn.close().await;
                    return Err("should not connected to MQTT broker".to_string());
                }
            }
            let _ = conn.close().await;
            Ok(())
        } else {
            Err("not support scheme".to_string())
        }
    })
}

fn test_stats(
    runtime: &Runtime,
    state: &routes::State,
    network_id: &str,
    is_rumqttd: bool,
) -> Result<(), String> {
    let server = new_test_server(state)?;

    runtime.block_on(async {
        let mut recv_dldata = false;
        let mut recv_ctrl = false;
        for _ in 0..WAIT_COUNT {
            let req = server
                .get(format!("/coremgr/api/v1/network/{}/stats", network_id).as_str())
                .add_header(
                    header::AUTHORIZATION,
                    HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
                );
            let resp = req.await;
            let status = resp.status_code();
            if status != StatusCode::OK {
                return Err(format!(
                    "API not 200, status: {}, body: {}",
                    status,
                    resp.text()
                ));
            }
            let body = resp.text();
            let (dldata_stats, ctrl_stats) =
                match serde_json::from_str::<GetNetworkStatsRes>(body.as_str()) {
                    Err(e) => {
                        return Err(format!("unexpected response format: {}, body: {}", e, body));
                    }
                    Ok(body) => (body.data.dldata, body.data.ctrl),
                };
            if !recv_dldata && (dldata_stats.messages > 0 || dldata_stats.publish_rate > 0.0) {
                recv_dldata = true;
            }
            if !recv_ctrl && (ctrl_stats.messages > 0 || ctrl_stats.publish_rate > 0.0) {
                recv_ctrl = true;
            }
            if recv_dldata && recv_ctrl {
                return Ok(());
            }

            if is_rumqttd {
                return Ok(());
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        Err("stats not changed".to_string())
    })
}

fn test_uldata(
    runtime: &Runtime,
    state: &routes::State,
    network_id: &str,
    body: &PostNetworkUlDataBody, // use "amqp" as payload to check stats
    is_rumqttd: bool,
) -> Result<(), String> {
    let server = new_test_server(state)?;

    let req = server
        .post(format!("/coremgr/api/v1/network/{}/uldata", network_id).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(body);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        let body = resp.text();
        if is_rumqttd {
            if let Ok(e) = serde_json::from_str::<ApiError>(body.as_str()) {
                if e.code.as_str() == err::E_PARAM {
                    return Ok(());
                }
            }
        }
        return Err(format!("API not 204, status: {}, body: {}", status, body));
    }
    if is_rumqttd {
        return Err("rumqttd should response 400".to_string());
    }
    Ok(())
}

fn create_network(
    runtime: &Runtime,
    state: &routes::State,
    param: &PostNetwork,
) -> Result<PostNetworkResData, String> {
    let server = new_test_server(state)?;

    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(param);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::OK {
        return Err(format!(
            "API not 200, status: {}, body: {}",
            status,
            resp.text()
        ));
    }
    let body = resp.text();
    match serde_json::from_str::<PostNetworkRes>(body.as_str()) {
        Err(e) => Err(format!(
            "unexpected response format: {}, body: {}",
            e,
            resp.text()
        )),
        Ok(body) => Ok(body.data),
    }
}

fn create_network_dup(
    runtime: &Runtime,
    state: &routes::State,
    param: &PostNetwork,
) -> Result<(), String> {
    let server = new_test_server(state)?;

    let req = server
        .post("/coremgr/api/v1/network")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(param);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::BAD_REQUEST {
        return Err(format!(
            "API not 400, status: {}, body: {}",
            status,
            resp.text()
        ));
    }
    let body = resp.text();
    match serde_json::from_str::<ApiError>(body.as_str()) {
        Err(e) => Err(format!("unexpected response format: {}, body: {}", e, body)),
        Ok(body) => expect(body.code.as_str()).to_equal("err_broker_network_exist"),
    }
}

/// Checks the specified queue that:
/// - Can connect to the specified queue.
/// - Cannot connect to the opposite type of the queue.
async fn check_queue(host_uri: &str, password: &str, unit: &str, code: &str) -> Result<(), String> {
    let username = to_username(QueueType::Network, unit, code);
    let uri = host_uri.replace("://", format!("://{}:{}@", username, password).as_str());

    if host_uri.starts_with("amqp") {
        let opts = AmqpConnectionOptions::new(format!("{}/{}", uri, username));
        let mut conn = AmqpConnection::new(opts)?;
        let opts = AmqpQueueOptions::new(format!("broker.{}.dldata", username))
            .is_recv(true)
            .reliable(true)
            .broadcast(false);
        let mut queue = AmqpQueue::new(opts, &conn)?;
        queue.set_msg_handler(Arc::new(TestDummyHandler {}));
        let opts = MqttConnectionOptions::new(uri.replace("amqp", "mqtt"));
        let mut opposite_conn = MqttConnection::new(opts)?;
        if let Err(e) = opposite_conn.connect() {
            return Err(format!("connect opposite broker error: {}", e));
        }
        if let Err(e) = conn.connect() {
            let _ = opposite_conn.close().await;
            return Err(format!("connect AMQP broker error: {}", e));
        }
        if let Err(e) = queue.connect() {
            let _ = conn.close().await;
            let _ = opposite_conn.close().await;
            return Err(format!("connect AMQP queue error: {}", e));
        }

        for _ in 0..WAIT_COUNT {
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
            if queue.status() == QueueStatus::Connected {
                let _ = queue.close().await;
                let _ = conn.close().await;
                let _ = opposite_conn.close().await;
                match opposite_conn.status() {
                    ConnStatus::Connected => {
                        return Err("should not connected to opposite".to_string());
                    }
                    _ => return Ok(()),
                }
            }
        }
        let _ = queue.close().await;
        let _ = conn.close().await;
        let _ = opposite_conn.close().await;
        Err("AMQP queue not connected".to_string())
    } else if host_uri.starts_with("mqtt") {
        let opts =
            AmqpConnectionOptions::new(format!("{}/{}", uri, username).replace("mqtt", "amqp"));
        let mut opposite_conn = AmqpConnection::new(opts)?;
        let opts = MqttConnectionOptions::new(uri);
        let mut conn = MqttConnection::new(opts)?;
        let opts = MqttQueueOptions::new(format!("broker.{}.dldata", username))
            .is_recv(true)
            .reliable(true)
            .broadcast(false);
        let mut queue = MqttQueue::new(opts, &conn)?;
        queue.set_msg_handler(Arc::new(TestDummyHandler {}));
        if let Err(e) = opposite_conn.connect() {
            return Err(format!("connect opposite broker error: {}", e));
        }
        if let Err(e) = conn.connect() {
            let _ = opposite_conn.close().await;
            return Err(format!("connect MQTT broker error: {}", e));
        }
        if let Err(e) = queue.connect() {
            let _ = conn.close().await;
            let _ = opposite_conn.close().await;
            return Err(format!("connect MQTT queue error: {}", e));
        }

        for _ in 0..WAIT_COUNT {
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
            if conn.status() == ConnStatus::Connected {
                let _ = queue.close().await;
                let _ = conn.close().await;
                let _ = opposite_conn.close().await;
                match opposite_conn.status() {
                    ConnStatus::Connected => {
                        return Err("should not connected to opposite".to_string());
                    }
                    _ => return Ok(()),
                }
            }
        }
        let _ = queue.close().await;
        let _ = conn.close().await;
        let _ = opposite_conn.close().await;
        Err("MQTT queue not connected".to_string())
    } else {
        Err("not support scheme".to_string())
    }
}

/// To get `hostUri` of the network.
fn get_host_uri(runtime: &Runtime, state: &routes::State, uri: &str) -> Result<String, String> {
    let server = new_test_server(state)?;
    let req = server.get(uri).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    if resp.status_code() != StatusCode::OK {
        return Err(format!("get {} error: {}", uri, resp.text()));
    }
    match serde_json::from_str::<GetNetworkRes>(resp.text().as_str()) {
        Err(e) => Err(format!("unexpected response format: {}", e)),
        Ok(body) => Ok(body.data.host_uri),
    }
}
