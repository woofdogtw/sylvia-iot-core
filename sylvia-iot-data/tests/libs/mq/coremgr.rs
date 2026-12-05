use std::{collections::HashMap, sync::Arc, time::Duration};

use jiff::{SignedDuration, Timestamp};
use laboratory::{SpecContext, expect};
use serde::Serialize;
use serde_json::{Map, Value};
use tokio::time;

use general_mq::{
    AmqpConnection, AmqpConnectionOptions, AmqpQueueOptions, MqttConnection, MqttConnectionOptions,
    MqttQueueOptions, MsgProps, Queue, QueueOptions,
    connection::GmqConnection,
    queue::{GmqQueue, Status},
};
use sylvia_iot_corelib::{constants::MqEngine, strings};
use sylvia_iot_coremgr::libs::mq::msg::{self, DataKind, DataMsg, DataOperation, Message as _};
use sylvia_iot_data::{
    libs::{config::DataData as DataMqConfig, mq::coremgr},
    models::{
        Model,
        coremgr_opdata::{ListOptions as CmOpDataOpts, ListQueryCond as CmOpDataCond},
    },
};

use super::STATE;
use crate::{TestState, WAIT_COUNT, WAIT_TICK};

#[derive(Serialize)]
#[serde(untagged)]
enum SendDataMsg {
    CmOpData { kind: String, data: CmOpData },
}

#[derive(Clone, Serialize)]
struct CmOpData {
    #[serde(rename = "dataId")]
    data_id: String,
    #[serde(rename = "reqTime")]
    req_time: String,
    #[serde(rename = "resTime")]
    res_time: String,
    #[serde(rename = "latencyMs")]
    latency_ms: i64,
    status: isize,
    #[serde(rename = "sourceIp")]
    source_ip: String,
    method: String,
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<Map<String, Value>>,
    #[serde(rename = "userId")]
    user_id: String,
    #[serde(rename = "clientId")]
    client_id: String,
    #[serde(rename = "errCode", skip_serializing_if = "Option::is_none")]
    err_code: Option<String>,
    #[serde(rename = "errMessage", skip_serializing_if = "Option::is_none")]
    err_message: Option<String>,
}

pub fn before_all_fn(state: &mut HashMap<&'static str, TestState>) -> () {
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap();

    let mut queue = match mq_engine.as_str() {
        MqEngine::RABBITMQ => {
            let opts = AmqpConnectionOptions::new(crate::TEST_AMQP_HOST_URI.to_string());
            let mut conn = match AmqpConnection::new(opts) {
                Err(e) => panic!("create AMQP connection error: {}", e),
                Ok(conn) => conn,
            };
            let _ = conn.connect();
            state.mq_conn = Some(Box::new(conn.clone()));

            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("coremgr.data".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            match Queue::new(opts) {
                Err(e) => panic!("create AMQP send queue error: {}", e),
                Ok(q) => q,
            }
        }
        MqEngine::EMQX => {
            let opts = MqttConnectionOptions::new(crate::TEST_MQTT_HOST_URI.to_string());
            let mut conn = match MqttConnection::new(opts) {
                Err(e) => panic!("create MQTT connection error: {}", e),
                Ok(conn) => conn,
            };
            let _ = conn.connect();
            state.mq_conn = Some(Box::new(conn.clone()));

            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("coremgr.data".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false)
                    .shared_prefix(Some("$share/sylvia-iot-data/".to_string())),
                &conn,
            );
            match Queue::new(opts) {
                Err(e) => panic!("create MQTT send queue error: {}", e),
                Ok(q) => q,
            }
        }
        s => panic!("unsupport engine {}", s),
    };
    if let Err(e) = queue.connect() {
        panic!("connect queue error: {}", e);
    }
    state.data_queue = Some(queue.clone());

    runtime.block_on(async {
        if matches!(
            time::timeout(
                Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64),
                queue.status_watch().wait_for(|s| *s == Status::Connected)
            )
            .await,
            Ok(Ok(_))
        ) {
            return;
        }
        panic!("cannot connect to send queue");
    });
}

pub fn after_all_fn(state: &mut HashMap<&'static str, TestState>) -> () {
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    if let Some(mut q) = state.data_queue.take() {
        runtime.block_on(async move {
            let _ = q.close().await;
        });
    }

    if let Some(mut conn) = state.mq_conn.take() {
        runtime.block_on(async move {
            let _ = conn.close().await;
        });
    }
}

/// Test new data queue with default options.
pub fn new_default(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    create_default_queue(state)
}

/// Test new data queue with manual options.
pub fn new_manual(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let mq_conns = state.recv_conns.as_mut().unwrap();
    let model = Arc::new(state.sqlite.as_ref().unwrap().clone());

    let queue = match mq_engine {
        MqEngine::RABBITMQ => {
            let conf = DataMqConfig {
                url: Some(crate::TEST_AMQP_HOST_URI.to_string()),
                prefetch: Some(1),
                ..Default::default()
            };
            match coremgr::new(model, mq_conns, None, &conf) {
                Err(e) => return Err(e.to_string()),
                Ok(q) => q,
            }
        }
        MqEngine::EMQX => {
            let conf = DataMqConfig {
                url: Some(crate::TEST_MQTT_HOST_URI.to_string()),
                shared_prefix: Some("$share/sylvia-iot-data/".to_string()),
                ..Default::default()
            };
            match coremgr::new(model, mq_conns, None, &conf) {
                Err(e) => return Err(e.to_string()),
                Ok(q) => q,
            }
        }
        _ => return Err(format!("unsupport MQ engine {}", mq_engine)),
    };
    let mut status = queue.status_watch();
    let connected = runtime.block_on(async {
        matches!(
            time::timeout(
                Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64),
                status.wait_for(|s| *s == Status::Connected)
            )
            .await,
            Ok(Ok(_))
        )
    });
    if connected {
        state.recv_queue = Some(queue);
        return Ok(());
    }
    state.recv_queue = Some(queue);
    Err("queue is not connected".to_string())
}

/// Test new data queue with the same host.
pub fn new_same_host(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let mq_conns = state.recv_conns.as_mut().unwrap();
    let model = Arc::new(state.sqlite.as_ref().unwrap().clone());

    let mut queue = match mq_engine {
        MqEngine::RABBITMQ => {
            let conf = DataMqConfig {
                url: Some(crate::TEST_AMQP_HOST_URI.to_string()),
                prefetch: Some(1),
                ..Default::default()
            };
            match coremgr::new(model, mq_conns, None, &conf) {
                Err(e) => return Err(e.to_string()),
                Ok(q) => q,
            }
        }
        MqEngine::EMQX => {
            let conf = DataMqConfig {
                url: Some(crate::TEST_MQTT_HOST_URI.to_string()),
                shared_prefix: Some("$share/sylvia-iot-data/".to_string()),
                ..Default::default()
            };
            match coremgr::new(model, mq_conns, None, &conf) {
                Err(e) => return Err(e.to_string()),
                Ok(q) => q,
            }
        }
        _ => return Err(format!("unsupport MQ engine {}", mq_engine)),
    };
    runtime.block_on(async move {
        if matches!(
            time::timeout(
                Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64),
                queue.status_watch().wait_for(|s| *s == Status::Connected)
            )
            .await,
            Ok(Ok(_))
        ) {
            if let Err(e) = queue.close().await {
                return Err(format!("close queue error: {}", e));
            }
            return Ok(());
        }
        if let Err(e) = queue.close().await {
            return Err(format!("close queue error: {}", e));
        }
        Err("queue is not connected".to_string())
    })?;

    let model = Arc::new(state.sqlite.as_ref().unwrap().clone());
    let queue = match mq_engine {
        MqEngine::RABBITMQ => {
            let conf = DataMqConfig {
                url: Some(crate::TEST_AMQP_HOST_URI.to_string()),
                prefetch: Some(1),
                ..Default::default()
            };
            match coremgr::new(model, mq_conns, None, &conf) {
                Err(e) => return Err(e.to_string()),
                Ok(q) => q,
            }
        }
        MqEngine::EMQX => {
            let conf = DataMqConfig {
                url: Some(crate::TEST_MQTT_HOST_URI.to_string()),
                shared_prefix: Some("$share/sylvia-iot-data/".to_string()),
                ..Default::default()
            };
            match coremgr::new(model, mq_conns, None, &conf) {
                Err(e) => return Err(e.to_string()),
                Ok(q) => q,
            }
        }
        _ => return Err(format!("unsupport MQ engine {}", mq_engine)),
    };
    let mut status = queue.status_watch();
    let connected = runtime.block_on(async {
        matches!(
            time::timeout(
                Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64),
                status.wait_for(|s| *s == Status::Connected)
            )
            .await,
            Ok(Ok(_))
        )
    });
    if connected {
        state.recv_queue = Some(queue);
        return Ok(());
    }
    state.recv_queue = Some(queue);

    Ok(())
}

/// Test new managers with wrong options.
pub fn new_wrong_opts(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mq_conns = state.recv_conns.as_mut().unwrap();
    let model = state.sqlite.as_ref().unwrap();

    let conf = DataMqConfig {
        url: None,
        prefetch: Some(1),
        ..Default::default()
    };
    if let Ok(q) = coremgr::new(Arc::new(model.clone()), mq_conns, None, &conf) {
        state.recv_queue = Some(q);
        return Err("data queue should not be created".to_string());
    }

    let conf = DataMqConfig {
        url: Some("".to_string()),
        prefetch: Some(1),
        ..Default::default()
    };
    if let Ok(q) = coremgr::new(Arc::new(model.clone()), mq_conns, None, &conf) {
        state.recv_queue = Some(q);
        return Err("data queue should not be created".to_string());
    }

    let conf = DataMqConfig {
        url: Some("http://localhost".to_string()),
        prefetch: Some(1),
        ..Default::default()
    };
    if let Ok(q) = coremgr::new(Arc::new(model.clone()), mq_conns, None, &conf) {
        state.recv_queue = Some(q);
        return Err("data queue should not be created".to_string());
    }

    Ok(())
}

/// Test operation kind data.
pub fn operation(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    create_default_queue(state)?;
    let send_queue = state.data_queue.as_mut().unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap();

    runtime.block_on(async {
        let now = Timestamp::now();
        let data = SendDataMsg::CmOpData {
            kind: "operation".to_string(),
            data: CmOpData {
                data_id: "data_id1".to_string(),
                req_time: strings::time_str(&now),
                res_time: strings::time_str(&(now + SignedDuration::from_nanos(1000000))),
                latency_ms: 1,
                status: 200,
                source_ip: "::1".to_string(),
                method: "GET".to_string(),
                path: "/path".to_string(),
                body: None,
                user_id: "user_id1".to_string(),
                client_id: "client_id1".to_string(),
                err_code: None,
                err_message: None,
            },
        };
        let payload = match serde_json::to_vec(&data) {
            Err(e) => return Err(format!("marshal data1 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = send_queue.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send data1 error: {}", e));
        }

        let data = SendDataMsg::CmOpData {
            kind: "operation".to_string(),
            data: CmOpData {
                data_id: "data_id2".to_string(),
                req_time: strings::time_str(&now),
                res_time: strings::time_str(&(now + SignedDuration::from_nanos(2000000))),
                latency_ms: 2,
                status: 400,
                source_ip: "::1".to_string(),
                method: "POST".to_string(),
                path: "/path".to_string(),
                body: Some(Map::new()),
                user_id: "user_id2".to_string(),
                client_id: "client_id2".to_string(),
                err_code: Some("err_param".to_string()),
                err_message: Some("error parameter".to_string()),
            },
        };
        let payload = match serde_json::to_vec(&data) {
            Err(e) => return Err(format!("marshal data2 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = send_queue.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send data2 error: {}", e));
        }

        let mut count = 0;
        for _ in 0..20 {
            let cond = CmOpDataCond::default();
            let opts = CmOpDataOpts {
                cond: &cond,
                offset: None,
                limit: None,
                sort: None,
                cursor_max: None,
            };
            match model.coremgr_opdata().list(&opts, None).await {
                Err(e) => return Err(format!("get data error: {}", e)),
                Ok((list, _cursor)) => {
                    count = list.len();
                    if count != 2 {
                        time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                    return Ok(());
                }
            }
        }
        Err(format!("data count error: {}/2", count))
    })
}

/// Test operation kind data with wrong content.
pub fn operation_wrong(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    create_default_queue(state)?;
    let send_queue = state.data_queue.as_mut().unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    runtime.block_on(async {
        if let Err(e) = send_queue.send_msg(vec![], MsgProps::new()).await {
            return Err(format!("send kind error: {}", e));
        }

        let now = Timestamp::now();
        let mut content = CmOpData {
            data_id: "data_id1".to_string(),
            req_time: "2022-20-28T00:00:00Z".to_string(),
            res_time: strings::time_str(&now),
            latency_ms: 1,
            status: 200,
            source_ip: "::1".to_string(),
            method: "GET".to_string(),
            path: "/path".to_string(),
            body: None,
            user_id: "user_id1".to_string(),
            client_id: "client_id1".to_string(),
            err_code: None,
            err_message: None,
        };
        let data = SendDataMsg::CmOpData {
            kind: "operation".to_string(),
            data: content.clone(),
        };
        let payload = match serde_json::to_vec(&data) {
            Err(e) => return Err(format!("marshal wrong req_time error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = send_queue.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send wrong req_time error: {}", e));
        }

        content.req_time = strings::time_str(&now);
        content.res_time = "2022-20-28T00:00:00Z".to_string();
        let data = SendDataMsg::CmOpData {
            kind: "operation".to_string(),
            data: content.clone(),
        };
        let payload = match serde_json::to_vec(&data) {
            Err(e) => return Err(format!("marshal wrong res_time error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = send_queue.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send wrong res_time error: {}", e));
        }

        content.res_time = strings::time_str(&now);
        content.path = "/a\0b".to_string();
        let data = SendDataMsg::CmOpData {
            kind: "operation".to_string(),
            data: content,
        };
        let payload = match serde_json::to_vec(&data) {
            Err(e) => return Err(format!("marshal NUL error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = send_queue.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send NUL error: {}", e));
        }

        Ok(())
    })
}

/// Test operation data in protobuf with right and wrong content.
pub fn operation_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    create_default_queue(state)?;
    let send_queue = state.data_queue.as_mut().unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap();

    runtime.block_on(async {
        let now = Timestamp::now().as_millisecond();
        let mut body = Map::new();
        body.insert("key".to_string(), Value::String("value".to_string()));
        let data = DataOperation {
            data_id: "data_id".to_string(),
            req_time: now,
            res_time: now + 10,
            latency_ms: 10,
            status: 200,
            source_ip: "::1".to_string(),
            method: "POST".to_string(),
            path: "/path".to_string(),
            body: Some(msg::json_to_bytes(&body)),
            user_id: "user_id".to_string(),
            client_id: "client_id".to_string(),
            err_code: None,
            err_message: None,
        };
        let encode = |data: &DataOperation| {
            DataMsg {
                kind: Some(DataKind::Operation(data.clone())),
            }
            .encode_to_vec()
        };
        let mut nul_id = data.clone();
        nul_id.data_id = "a\0b".to_string();
        let mut nul_body = data.clone();
        nul_body.body = Some(b"{\"key\":\"a\\u0000b\"}".to_vec());
        let mut no_body = data.clone();
        no_body.data_id = "data_id2".to_string();
        no_body.body = None;
        let mut wrong_body = data.clone();
        wrong_body.body = Some(b"[]".to_vec());
        let payloads = vec![
            (encode(&data), Some("text/plain")),
            (vec![0xff, 0xff], Some(msg::PROTOBUF)),
            (DataMsg { kind: None }.encode_to_vec(), Some(msg::PROTOBUF)),
            (encode(&nul_id), Some(msg::PROTOBUF)),
            (encode(&nul_body), Some(msg::PROTOBUF)),
            (encode(&wrong_body), Some(msg::PROTOBUF)),
            (encode(&data), Some(msg::PROTOBUF)),
            (encode(&no_body), Some(msg::PROTOBUF)),
        ];
        for (i, (payload, content_type)) in payloads.into_iter().enumerate() {
            if let Err(e) = send_queue
                .send_msg(payload, MsgProps::new().content_type(content_type))
                .await
            {
                return Err(format!("send data {} error: {}", i, e));
            }
        }

        let mut list = vec![];
        for _ in 0..WAIT_COUNT {
            let cond = CmOpDataCond::default();
            let opts = CmOpDataOpts {
                cond: &cond,
                offset: None,
                limit: None,
                sort: None,
                cursor_max: None,
            };
            list = match model.coremgr_opdata().list(&opts, None).await {
                Err(e) => return Err(format!("get data error: {}", e)),
                Ok((list, _cursor)) => list,
            };
            if list.len() > 1 {
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        expect(list.len()).to_equal(2)?;
        for item in list.iter() {
            expect(item.req_time.as_millisecond()).to_equal(now)?;
            expect(item.path.as_str()).to_equal("/path")?;
            match item.data_id.as_str() {
                "data_id" => expect(item.body.clone()).to_equal(Some(body.clone()))?,
                _ => expect(item.body.clone()).to_equal(None)?,
            }
        }
        Ok(())
    })
}

/// Create receive queue for the mq library with default configurations.
fn create_default_queue(state: &mut TestState) -> Result<(), String> {
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let mq_conns = state.recv_conns.as_mut().unwrap();
    let model = Arc::new(state.sqlite.as_ref().unwrap().clone());

    let queue = match mq_engine {
        MqEngine::RABBITMQ => {
            let conf = DataMqConfig {
                url: Some(crate::TEST_AMQP_HOST_URI.to_string()),
                ..Default::default()
            };
            match coremgr::new(model, mq_conns, None, &conf) {
                Err(e) => return Err(e.to_string()),
                Ok(q) => q,
            }
        }
        MqEngine::EMQX => {
            let conf = DataMqConfig {
                url: Some(crate::TEST_MQTT_HOST_URI.to_string()),
                shared_prefix: Some("$share/sylvia-iot-data/".to_string()),
                ..Default::default()
            };
            match coremgr::new(model, mq_conns, None, &conf) {
                Err(e) => return Err(e.to_string()),
                Ok(q) => q,
            }
        }
        _ => return Err(format!("unsupport MQ engine {}", mq_engine)),
    };
    let mut status = queue.status_watch();
    let connected = runtime.block_on(async {
        matches!(
            time::timeout(
                Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64),
                status.wait_for(|s| *s == Status::Connected)
            )
            .await,
            Ok(Ok(_))
        )
    });
    if connected {
        state.recv_queue = Some(queue);
        return Ok(());
    }
    state.recv_queue = Some(queue);
    Err("queue is not connected".to_string())
}
