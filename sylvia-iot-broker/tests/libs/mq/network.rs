use std::{
    collections::HashMap,
    error::Error as StdError,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use laboratory::{SpecContext, expect};
use serde::{self, Deserialize, Serialize};
use serde_json::{self, Map, Value, json};
use tokio::time;

use general_mq::{
    AmqpQueueOptions, MqttQueueOptions, MsgProps, Queue, QueueOptions,
    queue::{
        EventHandler as MqEventHandler, GmqQueue, Message, MessageHandler as MqMessageHandler,
        Status as MqStatus,
    },
};
use sylvia_iot_broker::libs::mq::{
    Connection, MAX_DATA_MSG_SIZE, MgrStatus, Options,
    msg::{self, Format, Message as _, NetworkCtrlAddr, NetworkCtrlAddrRange, NetworkCtrlAddrs},
    network::{DlData, DlDataResult, EventHandler, NetworkCtrl, NetworkCtrlOp, NetworkMgr, UlData},
};

use super::{STATE, new_connection};
use crate::{TestState, WAIT_COUNT, WAIT_TICK, libs::libs::conn_host_uri};

/// Downlink data from broker to network.
#[derive(Debug, Deserialize)]
pub struct NetDlData {
    #[serde(rename = "dataId")]
    pub data_id: String,
    #[serde(rename = "pub")]
    pub publish: String,
    #[serde(rename = "expiresIn")]
    pub expires_in: i64,
    #[serde(rename = "networkAddr")]
    pub network_addr: String,
    pub data: String,
    pub extension: Option<Map<String, Value>>,
}

/// Uplink data from network to broker.
#[derive(Debug, Default, Serialize)]
pub struct NetUlData {
    pub time: String,
    #[serde(rename = "networkAddr")]
    pub network_addr: String,
    pub data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension: Option<Map<String, Value>>,
}

/// Downlink data result when processing or completing data transfer to the device.
#[derive(Debug, Default, Serialize)]
pub struct NetDlDataResult {
    #[serde(rename = "dataId")]
    pub data_id: String,
    pub status: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

struct TestHandler {
    // Use Mutex to implement interior mutability.
    status_changed: Arc<Mutex<bool>>,
    recv_uldata: Arc<Mutex<Vec<Box<UlData>>>>,
    recv_dldata_result: Arc<Mutex<Vec<Box<DlDataResult>>>>,
}

struct TestDlDataHandler {
    // Use Mutex to implement interior mutability.
    status_connected: Arc<Mutex<bool>>,
    recv_dldata: Arc<Mutex<Vec<Box<DlData>>>>,
    recv_content_types: Arc<Mutex<Vec<Option<String>>>>,
}

struct TestCtrlDataHandler {
    // Use Mutex to implement interior mutability.
    status_connected: Arc<Mutex<bool>>,
    recv_ctrl: Arc<Mutex<Vec<Vec<u8>>>>,
    recv_content_types: Arc<Mutex<Vec<Option<String>>>>,
}

impl TestHandler {
    fn new() -> Self {
        TestHandler {
            status_changed: Arc::new(Mutex::new(false)),
            recv_uldata: Arc::new(Mutex::new(vec![])),
            recv_dldata_result: Arc::new(Mutex::new(vec![])),
        }
    }
}

#[async_trait]
impl EventHandler for TestHandler {
    async fn on_status_change(&self, _mgr: &NetworkMgr, _status: MgrStatus) {
        *self.status_changed.lock().unwrap() = true;
    }

    async fn on_uldata(&self, _mgr: &NetworkMgr, data: Box<UlData>) -> Result<(), ()> {
        let count;
        let mut error = false;
        {
            let mut mutex = self.recv_uldata.lock().unwrap();
            count = mutex.len();
            // Simulate error processing.
            if data.data == vec![0xee, 0x01] {
                error = true;
            }
            mutex.push(data);
        }
        if error && count == 0 {
            return Err(());
        }
        Ok(())
    }

    async fn on_dldata_result(&self, _mgr: &NetworkMgr, data: Box<DlDataResult>) -> Result<(), ()> {
        let count;
        let mut error = false;
        {
            let mut mutex = self.recv_dldata_result.lock().unwrap();
            count = mutex.len();
            // Simulate error processing.
            if data.data_id.as_str() == "error" {
                error = true;
            }
            mutex.push(data);
        }
        if error && count == 0 {
            return Err(());
        }
        Ok(())
    }
}

impl TestDlDataHandler {
    fn new() -> Self {
        TestDlDataHandler {
            status_connected: Arc::new(Mutex::new(false)),
            recv_dldata: Arc::new(Mutex::new(vec![])),
            recv_content_types: Arc::new(Mutex::new(vec![])),
        }
    }
}

#[async_trait]
impl MqEventHandler for TestDlDataHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, status: MqStatus) {
        if status == MqStatus::Connected {
            *self.status_connected.lock().unwrap() = true;
        }
    }
}

#[async_trait]
impl MqMessageHandler for TestDlDataHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, mq_msg: Box<dyn Message>) {
        let data = match mq_msg.content_type() {
            None => match serde_json::from_slice::<NetDlData>(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => DlData {
                    data_id: data.data_id,
                    publish: msg::time_to_ms(data.publish.as_str()),
                    expires_in: data.expires_in,
                    network_addr: data.network_addr,
                    data: match hex::decode(data.data.as_str()) {
                        Err(_) => return,
                        Ok(data) => data,
                    },
                    extension: data.extension.as_ref().map(msg::json_to_bytes),
                },
            },
            Some(_) => match DlData::decode(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => data,
            },
        };
        {
            self.recv_dldata.lock().unwrap().push(Box::new(data));
            self.recv_content_types
                .lock()
                .unwrap()
                .push(mq_msg.content_type().map(|t| t.to_string()));
        }
        let _ = mq_msg.ack().await;
    }
}

impl TestCtrlDataHandler {
    fn new() -> Self {
        TestCtrlDataHandler {
            status_connected: Arc::new(Mutex::new(false)),
            recv_ctrl: Arc::new(Mutex::new(vec![])),
            recv_content_types: Arc::new(Mutex::new(vec![])),
        }
    }
}

#[async_trait]
impl MqEventHandler for TestCtrlDataHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, status: MqStatus) {
        if status == MqStatus::Connected {
            *self.status_connected.lock().unwrap() = true;
        }
    }
}

#[async_trait]
impl MqMessageHandler for TestCtrlDataHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, mq_msg: Box<dyn Message>) {
        let data = mq_msg.payload().to_vec();
        {
            self.recv_ctrl.lock().unwrap().push(data);
            self.recv_content_types
                .lock()
                .unwrap()
                .push(mq_msg.content_type().map(|t| t.to_string()));
        }
        let _ = mq_msg.ack().await;
    }
}

/// Test new managers with default options.
pub fn new_default(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let handler = Arc::new(TestHandler::new());
    let mgr = NetworkMgr::new(conn_pool, &host_uri, opts, handler.clone())?;
    let status = mgr.status();
    let mq_status = mgr.mq_status();
    state.net_mgrs = Some(vec![mgr.clone()]);

    expect(mgr.unit_id()).equals("unit_id")?;
    expect(mgr.unit_code()).equals("unit_code")?;
    expect(mgr.id()).equals("id_network")?;
    expect(mgr.name()).equals("code_network")?;
    // The queues are not connected right after creating the manager.
    let result = runtime.block_on(mgr.wait_ready(Duration::ZERO));
    expect(result.is_err()).equals(true)?;
    expect(status == MgrStatus::NotReady).equals(true)?;
    expect(mq_status.dldata_resp == MqStatus::Closed).equals(true)?;

    for _ in 0..WAIT_COUNT {
        if *handler.status_changed.lock().unwrap() {
            break;
        }
        runtime.block_on(async { time::sleep(Duration::from_millis(WAIT_TICK)).await });
    }
    let status = mgr.status();
    let mq_status = mgr.mq_status();
    expect(status == MgrStatus::Ready).equals(true)?;
    expect(mq_status.uldata == MqStatus::Connected).equals(true)?;
    expect(mq_status.dldata == MqStatus::Connected).equals(true)?;
    expect(mq_status.dldata_resp == MqStatus::Closed).equals(true)?;
    expect(mq_status.dldata_result == MqStatus::Connected).equals(true)?;
    expect(mq_status.ctrl == MqStatus::Connected).equals(true)?;

    Ok(())
}

/// Test new managers with manual options.
pub fn new_manual(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "".to_string(),
        unit_code: "".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: Some(0),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr]);

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: Some(0),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs.as_mut().unwrap().push(mgr);

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: Some(1),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs.as_mut().unwrap().push(mgr);

    Ok(())
}

/// Test new managers with wrong options.
pub fn new_wrong_opts(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "".to_string(),
        unit_code: "unit_code".to_string(),
        ..Default::default()
    };
    expect(NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "".to_string(),
        ..Default::default()
    };
    expect(NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        ..Default::default()
    };
    expect(NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id".to_string(),
        ..Default::default()
    };
    expect(NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)
}

/// Test `close()`.
pub fn close(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: Some(0),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;

    match runtime.block_on(async move { mgr.close().await }) {
        Err(e) => Err(format!("close with error: {}", e)),
        Ok(_) => Ok(()),
    }
}

/// Test receiving uldata in JSON.
pub fn uldata(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_uldata(context, Format::Json)
}

/// Test receiving uldata in protobuf.
pub fn uldata_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_uldata(context, Format::Protobuf)
}

/// Test uldata with wrong parameter.
pub fn uldata_wrong(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue_send = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.uldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_send
        }
        Connection::Mqtt(conn, _status) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.uldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_send
        }
    };

    runtime.block_on(async move {
        let mut status = queue_send.status_watch();
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if !matches!(
            time::timeout(timeout, status.wait_for(|s| *s == MqStatus::Connected)).await,
            Ok(Ok(_))
        ) {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        if let Err(e) = queue_send
            .send_msg("{}".as_bytes().to_vec(), MsgProps::new())
            .await
        {
            return Err(format!("send UlData 0 error: {}", e));
        }
        let send_data1 = NetUlData {
            time: "asdlj".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data1) {
            Err(e) => return Err(format!("generate payload 1 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send UlData 1 error: {}", e));
        }
        let send_data2 = NetUlData {
            time: "2022-01-02T03:04:05Z".to_string(),
            network_addr: "".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data2) {
            Err(e) => return Err(format!("generate payload 2 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send UlData 2 error: {}", e));
        }
        let send_data3 = NetUlData {
            time: "2022-01-02T03:04:05Z".to_string(),
            network_addr: "addr".to_string(),
            data: "zz".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data3) {
            Err(e) => return Err(format!("generate payload 3 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send UlData 3 error: {}", e));
        }
        let send_data4 = NetUlData {
            time: "2022-01-02T03:04:05Z".to_string(),
            network_addr: "addr".to_string(),
            data: "00".repeat(MAX_DATA_MSG_SIZE / 2),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data4) {
            Err(e) => return Err(format!("generate payload 4 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send UlData 4 error: {}", e));
        }
        let send_data5 = NetUlData {
            time: "2022-01-02T03:04:05Z".to_string(),
            network_addr: "a\0b".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data5) {
            Err(e) => return Err(format!("generate payload 5 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send UlData 5 error: {}", e));
        }
        time::sleep(Duration::from_secs(1)).await;
        expect(handler.recv_uldata.lock().unwrap().len()).equals(0)?;

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// Test protobuf uldata with wrong parameters and unknown content type.
pub fn uldata_wrong_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue_send = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.uldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_send
        }
        Connection::Mqtt(conn, _status) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.uldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_send
        }
    };

    runtime.block_on(async move {
        let mut status = queue_send.status_watch();
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if !matches!(
            time::timeout(timeout, status.wait_for(|s| *s == MqStatus::Connected)).await,
            Ok(Ok(_))
        ) {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let data = UlData {
            network_addr: "addr".to_string(),
            ..Default::default()
        };
        if let Err(e) = queue_send
            .send_msg(
                data.encode_to_vec(),
                MsgProps::new().content_type(Some("text/plain")),
            )
            .await
        {
            return Err(format!("send UlData 0 error: {}", e));
        }
        let mut payloads = vec![vec![0xff, 0xff]];
        let datas = vec![
            UlData {
                network_addr: "".to_string(),
                ..Default::default()
            },
            UlData {
                network_addr: "a\0b".to_string(),
                ..Default::default()
            },
            UlData {
                network_addr: "addr".to_string(),
                extension: Some(b"{\"key\":\"a\\u0000b\"}".to_vec()),
                ..Default::default()
            },
            UlData {
                network_addr: "addr".to_string(),
                extension: Some(b"[]".to_vec()),
                ..Default::default()
            },
            UlData {
                network_addr: "addr".to_string(),
                data: vec![0; MAX_DATA_MSG_SIZE / 2],
                ..Default::default()
            },
        ];
        for data in datas.iter() {
            payloads.push(data.encode_to_vec());
        }
        for (i, payload) in payloads.into_iter().enumerate() {
            if let Err(e) = queue_send
                .send_msg(payload, MsgProps::new().content_type(Some(msg::PROTOBUF)))
                .await
            {
                return Err(format!("send UlData {} error: {}", i + 1, e));
            }
        }
        time::sleep(Duration::from_secs(1)).await;
        expect(handler.recv_uldata.lock().unwrap().len()).equals(0)?;

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// Test generating dldata in JSON.
pub fn dldata(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata(context, Format::Json)
}

/// Test generating dldata in protobuf.
pub fn dldata_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata(context, Format::Protobuf)
}

/// Test receiving dldata-result in JSON.
pub fn dldata_result(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata_result(context, Format::Json)
}

/// Test receiving dldata-result in protobuf.
pub fn dldata_result_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata_result(context, Format::Protobuf)
}

/// Test dldata-result with wrong parameter.
pub fn dldata_result_wrong(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;

    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue_send = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.network.unit_code.code_network.dldata-result".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_send
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.network.unit_code.code_network.dldata-result".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_send
        }
    };

    runtime.block_on(async move {
        let mut status = queue_send.status_watch();
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if !matches!(
            time::timeout(timeout, status.wait_for(|s| *s == MqStatus::Connected)).await,
            Ok(Ok(_))
        ) {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        if let Err(e) = queue_send
            .send_msg("{}".as_bytes().to_vec(), MsgProps::new())
            .await
        {
            return Err(format!("send DlDataResult 0 error: {}", e));
        }
        let send_data1 = NetDlDataResult {
            data_id: "".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data1) {
            Err(e) => return Err(format!("generate payload 1 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlDataResult 1 error: {}", e));
        }
        let send_data2 = NetDlDataResult {
            data_id: "1".to_string(),
            message: Some("".to_string()),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data2) {
            Err(e) => return Err(format!("generate payload 2 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlDataResult 2 error: {}", e));
        }
        let send_data3 = NetDlDataResult {
            data_id: "a\0b".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data3) {
            Err(e) => return Err(format!("generate payload 3 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlDataResult 3 error: {}", e));
        }
        time::sleep(Duration::from_secs(1)).await;
        expect(handler.recv_dldata_result.lock().unwrap().len()).equals(0)?;

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// Test protobuf dldata-result with wrong parameters and unknown content type.
pub fn dldata_result_wrong_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;

    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue_send = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.network.unit_code.code_network.dldata-result".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_send
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.network.unit_code.code_network.dldata-result".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_send
        }
    };

    runtime.block_on(async move {
        let mut status = queue_send.status_watch();
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if !matches!(
            time::timeout(timeout, status.wait_for(|s| *s == MqStatus::Connected)).await,
            Ok(Ok(_))
        ) {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let data = DlDataResult {
            data_id: "1".to_string(),
            ..Default::default()
        };
        if let Err(e) = queue_send
            .send_msg(
                data.encode_to_vec(),
                MsgProps::new().content_type(Some("text/plain")),
            )
            .await
        {
            return Err(format!("send DlDataResult 0 error: {}", e));
        }
        let mut payloads = vec![vec![0xff, 0xff]];
        let datas = vec![
            DlDataResult {
                data_id: "".to_string(),
                ..Default::default()
            },
            DlDataResult {
                data_id: "1".to_string(),
                message: Some("".to_string()),
                ..Default::default()
            },
            DlDataResult {
                data_id: "a\0b".to_string(),
                ..Default::default()
            },
            DlDataResult {
                data_id: "1".to_string(),
                message: Some("a\0b".to_string()),
                ..Default::default()
            },
        ];
        for data in datas.iter() {
            payloads.push(data.encode_to_vec());
        }
        for (i, payload) in payloads.into_iter().enumerate() {
            if let Err(e) = queue_send
                .send_msg(payload, MsgProps::new().content_type(Some(msg::PROTOBUF)))
                .await
            {
                return Err(format!("send DlDataResult {} error: {}", i + 1, e));
            }
        }
        time::sleep(Duration::from_secs(1)).await;
        expect(handler.recv_dldata_result.lock().unwrap().len()).equals(0)?;

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// Test generating ctrl data in JSON.
pub fn ctrl(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_ctrl(context, Format::Json)
}

/// Test generating ctrl data in protobuf.
pub fn ctrl_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_ctrl(context, Format::Protobuf)
}

/// Test changing the format of dldata while the manager is running.
pub fn dldata_switch_format(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format: Format::Json,
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue_handler = Arc::new(TestDlDataHandler::new());
    let _queue_result = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.dldata".to_string())
                    .is_recv(true)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.dldata".to_string())
                    .is_recv(true)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        for _ in 0..WAIT_COUNT {
            if *queue_handler.status_connected.lock().unwrap() {
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        if !*queue_handler.status_connected.lock().unwrap() {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        // Send JSON, Protobuf and JSON data by changing the format of the running manager.
        let mut sent = vec![];
        for (i, format) in [Format::Json, Format::Protobuf, Format::Json]
            .into_iter()
            .enumerate()
        {
            if i > 0 {
                time::sleep(Duration::from_millis(500)).await;
            }
            mgr.set_format(format);
            let data = DlData {
                data_id: (i + 1).to_string(),
                publish: 2000 + i as i64,
                expires_in: 3600,
                network_addr: "network_addr".to_string(),
                data: vec![i as u8],
                ..Default::default()
            };
            if let Err(e) = mgr.send_dldata(&data) {
                return Err(format!("send data {} error: {}", i + 1, e));
            }
            sent.push((data, format));
        }

        for _ in 0..WAIT_COUNT {
            if queue_handler.recv_dldata.lock().unwrap().len() >= sent.len() {
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        let recv = { queue_handler.recv_dldata.lock().unwrap().clone() };
        let content_types = { queue_handler.recv_content_types.lock().unwrap().clone() };
        if recv.len() != sent.len() {
            return Err(format!("receive {}/{} data", recv.len(), sent.len()));
        }
        for (data, content_type) in recv.iter().zip(content_types.iter()) {
            let (sent_data, format) = match sent.iter().find(|(d, _)| d.data_id == data.data_id) {
                None => return Err(format!("receive wrong data {}", data.data_id)),
                Some(item) => item,
            };
            expect(data.as_ref()).equals(sent_data)?;
            expect(content_type.as_deref()).equals(format.content_type())?;
        }

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// To test receiving uldata in the specified format.
fn test_uldata(context: &mut SpecContext<TestState>, format: Format) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format,
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let recv_uldata_count;
    let queue_send = match conn {
        Connection::Amqp(conn, _) => {
            recv_uldata_count = 3;
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.uldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_send
        }
        Connection::Mqtt(conn, _) => {
            recv_uldata_count = 2;
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.uldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_send
        }
    };

    runtime.block_on(async move {
        let mut status = queue_send.status_watch();
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if !matches!(
            time::timeout(timeout, status.wait_for(|s| *s == MqStatus::Connected)).await,
            Ok(Ok(_))
        ) {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let mut ext = Map::<String, Value>::new();
        ext.insert("key".to_string(), Value::String("value".to_string()));
        let send_data1 = UlData {
            time: msg::time_to_ms("2022-01-02T03:04:05.678Z"),
            network_addr: "addr1".to_string(),
            data: vec![0xee, 0x01],
            extension: Some(msg::json_to_bytes(&ext)),
        };
        let payload = encode_uldata(&send_data1, format)?;
        if let Err(e) = queue_send
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send UlData 1 error: {}", e));
        }
        let send_data2 = UlData {
            time: msg::time_to_ms("2023-01-02T03:04:05.678Z"),
            network_addr: "addr2".to_string(),
            data: vec![0xda, 0x02],
            extension: None,
        };
        let payload = encode_uldata(&send_data2, format)?;
        if let Err(e) = queue_send
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send UlData 2 error: {}", e));
        }
        for _ in 0..WAIT_COUNT {
            if handler.recv_uldata.lock().unwrap().len() < recv_uldata_count {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        if handler.recv_uldata.lock().unwrap().len() < recv_uldata_count {
            return Err(format!("receive {} uldata", {
                handler.recv_uldata.lock().unwrap().len()
            }));
        }

        let mut recv_1_count = recv_uldata_count - 1;
        let mut recv_2_count = 1;
        for _ in 0..recv_uldata_count {
            let recv_data = match { handler.recv_uldata.lock().unwrap().pop() } {
                None => return Err("receive no data".to_string()),
                Some(data) => data,
            };
            if recv_data.data == send_data1.data {
                if recv_1_count == 0 {
                    return Err("receive data-1 more than expect".to_string());
                }
                recv_1_count -= 1;
                expect(recv_data.as_ref()).equals(&send_data1)?;
            } else if recv_data.data == send_data2.data {
                if recv_2_count == 0 {
                    return Err("receive data-2 more than expect".to_string());
                }
                recv_2_count -= 1;
                expect(recv_data.as_ref()).equals(&send_data2)?;
            } else {
                return Err(format!("receive wrong data {:?}", recv_data.data));
            }
        }

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// To test generating dldata in the specified format.
fn test_dldata(context: &mut SpecContext<TestState>, format: Format) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format,
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue_handler = Arc::new(TestDlDataHandler::new());
    let _queue_result = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.dldata".to_string())
                    .is_recv(true)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.dldata".to_string())
                    .is_recv(true)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        for _ in 0..WAIT_COUNT {
            if *queue_handler.status_connected.lock().unwrap() {
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        if !*queue_handler.status_connected.lock().unwrap() {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let data1 = DlData {
            data_id: "1".to_string(),
            publish: 1001,
            expires_in: 3600,
            network_addr: "addr1".to_string(),
            data: vec![0xda, 0x01],
            extension: None,
        };
        if let Err(e) = mgr.send_dldata(&data1) {
            return Err(format!("send data1 error: {}", e));
        }
        let mut ext = Map::<String, Value>::new();
        ext.insert("key".to_string(), Value::String("value".to_string()));
        let data2 = DlData {
            data_id: "2".to_string(),
            publish: 2001,
            expires_in: 7200,
            network_addr: "addr2".to_string(),
            data: vec![0xda, 0x02],
            extension: Some(msg::json_to_bytes(&ext)),
        };
        if let Err(e) = mgr.send_dldata(&data2) {
            return Err(format!("send data2 error: {}", e));
        }

        for _ in 0..WAIT_COUNT {
            if queue_handler.recv_dldata.lock().unwrap().len() < 2 {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        if queue_handler.recv_dldata.lock().unwrap().len() < 2 {
            return Err(format!(
                "receive {}/2 data",
                queue_handler.recv_dldata.lock().unwrap().len()
            ));
        }

        for i in 0..2 {
            let data = match { queue_handler.recv_dldata.lock().unwrap().pop() } {
                None => return Err(format!("only receive {}/2 data", i)),
                Some(data) => data,
            };
            match data.data_id.as_str() {
                "1" => expect(data.as_ref()).equals(&data1)?,
                "2" => expect(data.as_ref()).equals(&data2)?,
                data_id => return Err(format!("receive wrong data {}", data_id)),
            }
        }
        expect_content_types(&queue_handler.recv_content_types, format)?;

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// To test receiving dldata-result in the specified format.
fn test_dldata_result(context: &mut SpecContext<TestState>, format: Format) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format,
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let recv_dldata_result_count;
    let queue_send = match conn {
        Connection::Amqp(conn, _) => {
            recv_dldata_result_count = 3;
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.network.unit_code.code_network.dldata-result".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_send
        }
        Connection::Mqtt(conn, _) => {
            recv_dldata_result_count = 2;
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.network.unit_code.code_network.dldata-result".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_send
        }
    };

    runtime.block_on(async move {
        let mut status = queue_send.status_watch();
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if !matches!(
            time::timeout(timeout, status.wait_for(|s| *s == MqStatus::Connected)).await,
            Ok(Ok(_))
        ) {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let send_data1 = DlDataResult {
            data_id: "error".to_string(),
            ..Default::default()
        };
        let payload = encode_dldata_result(&send_data1, format)?;
        if let Err(e) = queue_send
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send DlDataResult 1 error: {}", e));
        }
        let send_data2 = DlDataResult {
            data_id: "2".to_string(),
            status: 1,
            message: Some("message2".to_string()),
        };
        let payload = encode_dldata_result(&send_data2, format)?;
        if let Err(e) = queue_send
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send DlDataResult 2 error: {}", e));
        }
        for _ in 0..WAIT_COUNT {
            if handler.recv_dldata_result.lock().unwrap().len() < recv_dldata_result_count {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        if handler.recv_dldata_result.lock().unwrap().len() < recv_dldata_result_count {
            return Err(format!("receive {} dldata-result", {
                handler.recv_dldata_result.lock().unwrap().len()
            }));
        }

        let mut recv_1_count = recv_dldata_result_count - 1;
        let mut recv_2_count = 1;
        for _ in 0..recv_dldata_result_count {
            let recv_data = match { handler.recv_dldata_result.lock().unwrap().pop() } {
                None => return Err("receive no data".to_string()),
                Some(data) => data,
            };
            let data_id = recv_data.data_id.as_str();
            if data_id == "error" {
                if recv_1_count == 0 {
                    return Err("receive data-1 more than expect".to_string());
                }
                recv_1_count -= 1;
                expect(recv_data.as_ref()).equals(&send_data1)?;
            } else if data_id == "2" {
                if recv_2_count == 0 {
                    return Err("receive data-2 more than expect".to_string());
                }
                recv_2_count -= 1;
                expect(recv_data.as_ref()).equals(&send_data2)?;
            } else {
                return Err(format!("receive wrong data correlation {}", data_id));
            }
        }

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// To test generating ctrl data in the specified format.
fn test_ctrl(context: &mut SpecContext<TestState>, format: Format) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();

    let conn = new_connection(runtime, mq_engine)?;
    state.mq_conn = Some(conn.clone());
    let conn_pool = Arc::new(Mutex::new(HashMap::new()));
    let host_uri = conn_host_uri(mq_engine)?;
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_network".to_string(),
        name: "code_network".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format: Format::Json,
        ..Default::default()
    };
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    mgr.set_format(format);
    expect(mgr.format()).equals(format)?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue_handler = Arc::new(TestCtrlDataHandler::new());
    let _queue_result = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.ctrl".to_string())
                    .is_recv(true)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect ctrl queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.ctrl".to_string())
                    .is_recv(true)
                    .reliable(true)
                    .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect ctrl queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        for _ in 0..WAIT_COUNT {
            if *queue_handler.status_connected.lock().unwrap() {
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        if !*queue_handler.status_connected.lock().unwrap() {
            return Err("send queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let addr = |addr: &str| NetworkCtrlAddr {
            network_addr: addr.to_string(),
        };
        let addrs = |addrs: &[&str]| NetworkCtrlAddrs {
            network_addrs: addrs.iter().map(|a| a.to_string()).collect(),
        };
        let range = |start: &str, end: &str| NetworkCtrlAddrRange {
            start_addr: start.to_string(),
            end_addr: end.to_string(),
        };
        let ops = vec![
            NetworkCtrlOp::AddDevice(addr("addr1")),
            NetworkCtrlOp::AddDeviceBulk(addrs(&["addr2", "addr3"])),
            NetworkCtrlOp::AddDeviceRange(range("0001", "0002")),
            NetworkCtrlOp::DelDevice(addr("addr1")),
            NetworkCtrlOp::DelDeviceBulk(addrs(&["addr2", "addr3"])),
            NetworkCtrlOp::DelDeviceRange(range("0001", "0002")),
        ];
        let expect_jsons = vec![
            json!({"operation": "add-device", "new": {"networkAddr": "addr1"}}),
            json!({"operation": "add-device-bulk", "new": {"networkAddrs": ["addr2", "addr3"]}}),
            json!({"operation": "add-device-range", "new": {"startAddr": "0001", "endAddr": "0002"}}),
            json!({"operation": "del-device", "new": {"networkAddr": "addr1"}}),
            json!({"operation": "del-device-bulk", "new": {"networkAddrs": ["addr2", "addr3"]}}),
            json!({"operation": "del-device-range", "new": {"startAddr": "0001", "endAddr": "0002"}}),
        ];
        let count = ops.len();
        let mut ctrls = vec![];
        for (i, op) in ops.into_iter().enumerate() {
            let ctrl = NetworkCtrl {
                time: 1000 + i as i64,
                operation: Some(op),
            };
            if let Err(e) = mgr.send_ctrl(&ctrl).await {
                return Err(format!("send ctrl {} error: {}", i, e));
            }
            ctrls.push(ctrl);
        }
        let ctrl = NetworkCtrl {
            time: 0,
            operation: None,
        };
        if format == Format::Json {
            expect(mgr.send_ctrl(&ctrl).await.is_err()).equals(true)?;
        }

        for _ in 0..WAIT_COUNT {
            if queue_handler.recv_ctrl.lock().unwrap().len() >= count {
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        let recv_ctrl = { queue_handler.recv_ctrl.lock().unwrap().clone() };
        if recv_ctrl.len() != count {
            return Err(format!("receive {}/{} data", recv_ctrl.len(), count));
        }
        for (i, payload) in recv_ctrl.iter().enumerate() {
            match format {
                Format::Json => {
                    let mut ctrl = match serde_json::from_slice::<Map<String, Value>>(payload) {
                        Err(e) => return Err(format!("receive wrong ctrl {}: {}", i, e)),
                        Ok(ctrl) => ctrl,
                    };
                    let time = ctrl.remove("time");
                    expect(time).equals(Some(Value::String(msg::ms_to_time(1000 + i as i64))))?;
                    expect(Value::Object(ctrl)).equals(expect_jsons[i].clone())?;
                }
                Format::Protobuf => match NetworkCtrl::decode(payload.as_slice()) {
                    Err(e) => return Err(format!("receive wrong ctrl {}: {}", i, e)),
                    Ok(ctrl) => expect(&ctrl).equals(&ctrls[i])?,
                },
            }
        }
        expect_content_types(&queue_handler.recv_content_types, format)?;

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// To encode uplink data in the specified format.
fn encode_uldata(data: &UlData, format: Format) -> Result<Vec<u8>, String> {
    match format {
        Format::Json => {
            let data = NetUlData {
                time: msg::ms_to_time(data.time),
                network_addr: data.network_addr.clone(),
                data: hex::encode(data.data.as_slice()),
                extension: data
                    .extension
                    .as_ref()
                    .and_then(|ext| msg::bytes_to_json(ext).ok()),
            };
            serde_json::to_vec(&data).map_err(|e| format!("generate payload error: {}", e))
        }
        Format::Protobuf => Ok(data.encode_to_vec()),
    }
}

/// To encode downlink data result in the specified format.
fn encode_dldata_result(data: &DlDataResult, format: Format) -> Result<Vec<u8>, String> {
    match format {
        Format::Json => {
            let data = NetDlDataResult {
                data_id: data.data_id.clone(),
                status: data.status,
                message: data.message.clone(),
            };
            serde_json::to_vec(&data).map_err(|e| format!("generate payload error: {}", e))
        }
        Format::Protobuf => Ok(data.encode_to_vec()),
    }
}

/// To check that all received messages have the content type of the format.
fn expect_content_types(
    content_types: &Arc<Mutex<Vec<Option<String>>>>,
    format: Format,
) -> Result<(), String> {
    let content_types = { content_types.lock().unwrap().clone() };
    for content_type in content_types.iter() {
        expect(content_type.as_deref()).equals(format.content_type())?;
    }
    Ok(())
}
