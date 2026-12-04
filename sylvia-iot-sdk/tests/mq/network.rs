use std::{
    collections::HashMap,
    error::Error as StdError,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use hex;
use jiff::{SignedDuration, Timestamp};
use laboratory::{SpecContext, expect};
use serde::{self, Deserialize, Serialize};
use serde_json::{self, Map, Value};
use tokio::time;

use general_mq::{
    AmqpQueueOptions, Error as GmqError, MqttQueueOptions, MsgProps, Queue, QueueOptions,
    queue::{
        EventHandler as MqEventHandler, GmqQueue, Message, MessageHandler as MqMessageHandler,
        Status as MqStatus,
    },
};
use sylvia_iot_broker::libs::mq::msg::{self, Message as _};
use sylvia_iot_sdk::{
    mq::{
        Connection, Format, MgrStatus, Options,
        network::{DlData, DlDataResult, EventHandler, NetworkCtrlMsg, NetworkMgr, UlData},
    },
    util::strings,
};

use super::{MqEngine, STATE, conn_host_uri, new_connection};
use crate::{TestState, WAIT_COUNT, WAIT_TICK};

/// Uplink data from network to broker.
#[derive(Debug, Deserialize)]
struct NetUlData {
    time: String,
    #[serde(rename = "networkAddr")]
    network_addr: String,
    data: String,
    extension: Option<Map<String, Value>>,
}

/// Downlink data from broker to network.
#[derive(Serialize)]
struct NetDlData {
    #[serde(rename = "dataId")]
    data_id: String,
    #[serde(rename = "pub")]
    publish: String,
    #[serde(rename = "expiresIn")]
    expires_in: i64,
    #[serde(rename = "networkAddr")]
    network_addr: String,
    data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    extension: Option<Map<String, Value>>,
}

/// Downlink data result when processing or completing data transfer to the device.
#[derive(Debug, Deserialize)]
struct NetDlDataResult {
    #[serde(rename = "dataId")]
    data_id: String,
    status: i32,
    message: Option<String>,
}

/// Control message from broker to network servers.
#[derive(Serialize)]
#[serde(untagged)]
enum SendNetCtrlMsg {
    AddDevice {
        time: String,
        operation: String,
        new: NetCtrlAddr,
    },
    AddDeviceBulk {
        time: String,
        operation: String,
        new: NetCtrlAddrs,
    },
    AddDeviceRange {
        time: String,
        operation: String,
        new: NetCtrlAddrRange,
    },
    DelDevice {
        time: String,
        operation: String,
        new: NetCtrlAddr,
    },
    DelDeviceBulk {
        time: String,
        operation: String,
        new: NetCtrlAddrs,
    },
    DelDeviceRange {
        time: String,
        operation: String,
        new: NetCtrlAddrRange,
    },
}

/// Shared structure to keep simple design.
#[derive(Serialize)]
struct NetCtrlAddr {
    #[serde(rename = "networkAddr")]
    network_addr: String,
}

/// Shared structure to keep simple design.
#[derive(Serialize)]
struct NetCtrlAddrs {
    #[serde(rename = "networkAddrs")]
    network_addrs: Vec<String>,
}

/// Shared structure to keep simple design.
#[derive(Serialize)]
struct NetCtrlAddrRange {
    #[serde(rename = "startAddr")]
    pub start_addr: String,
    #[serde(rename = "endAddr")]
    pub end_addr: String,
}

struct NetCtrlMsgOp;

/// To encode test messages in the specified format.
trait TestEncode {
    fn encode(&self, format: Format) -> Result<Vec<u8>, String>;
}

struct TestHandler {
    // Use Mutex to implement interior mutability.
    status_changed: Arc<Mutex<bool>>,
    recv_dldata: Arc<Mutex<Vec<Box<DlData>>>>,
    recv_ctrl: Arc<Mutex<Vec<Box<NetworkCtrlMsg>>>>,
    is_dldata_recv: Arc<Mutex<bool>>,
    is_ctrl_recv: Arc<Mutex<bool>>,
}

#[derive(Clone)]
struct TestUlDataHandler {
    // Use Mutex to implement interior mutability.
    status_connected: Arc<Mutex<bool>>,
    recv_uldata: Arc<Mutex<Vec<Box<NetUlData>>>>,
    recv_content_types: Arc<Mutex<Vec<Option<String>>>>,
}

#[derive(Clone)]
struct TestDlDataResultHandler {
    // Use Mutex to implement interior mutability.
    status_connected: Arc<Mutex<bool>>,
    recv_dldata_result: Arc<Mutex<Vec<Box<NetDlDataResult>>>>,
    recv_content_types: Arc<Mutex<Vec<Option<String>>>>,
}

impl NetCtrlMsgOp {
    const ADD_DEVICE: &'static str = "add-device";
    const ADD_DEVICE_BULK: &'static str = "add-device-bulk";
    const ADD_DEVICE_RANGE: &'static str = "add-device-range";
    const DEL_DEVICE: &'static str = "del-device";
    const DEL_DEVICE_BULK: &'static str = "del-device-bulk";
    const DEL_DEVICE_RANGE: &'static str = "del-device-range";
}

impl TestHandler {
    fn new() -> Self {
        TestHandler {
            status_changed: Arc::new(Mutex::new(false)),
            recv_dldata: Arc::new(Mutex::new(vec![])),
            recv_ctrl: Arc::new(Mutex::new(vec![])),
            is_dldata_recv: Arc::new(Mutex::new(false)),
            is_ctrl_recv: Arc::new(Mutex::new(false)),
        }
    }
}

#[async_trait]
impl EventHandler for TestHandler {
    async fn on_status_change(&self, _mgr: &NetworkMgr, _status: MgrStatus) {
        *self.status_changed.lock().unwrap() = true;
    }

    async fn on_dldata(&self, _mgr: &NetworkMgr, data: Box<DlData>) -> Result<(), ()> {
        {
            let mut mutex = self.is_dldata_recv.lock().unwrap();
            if !*mutex {
                *mutex = true;
                return Err(()); // test AMQP NACK.
            }
        }

        let mut mutex = self.recv_dldata.lock().unwrap();
        mutex.push(data);
        Ok(())
    }

    async fn on_ctrl(&self, _mgr: &NetworkMgr, data: Box<NetworkCtrlMsg>) -> Result<(), ()> {
        {
            let mut mutex = self.is_ctrl_recv.lock().unwrap();
            if !*mutex {
                *mutex = true;
            }
        }

        let mut mutex = self.recv_ctrl.lock().unwrap();
        mutex.push(data);
        Ok(())
    }
}

impl TestUlDataHandler {
    fn new() -> Self {
        TestUlDataHandler {
            status_connected: Arc::new(Mutex::new(false)),
            recv_uldata: Arc::new(Mutex::new(vec![])),
            recv_content_types: Arc::new(Mutex::new(vec![])),
        }
    }
}

impl TestDlDataResultHandler {
    fn new() -> Self {
        TestDlDataResultHandler {
            status_connected: Arc::new(Mutex::new(false)),
            recv_dldata_result: Arc::new(Mutex::new(vec![])),
            recv_content_types: Arc::new(Mutex::new(vec![])),
        }
    }
}

#[async_trait]
impl MqEventHandler for TestUlDataHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, status: MqStatus) {
        if status == MqStatus::Connected {
            *self.status_connected.lock().unwrap() = true;
        }
    }
}

#[async_trait]
impl MqMessageHandler for TestUlDataHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, mq_msg: Box<dyn Message>) {
        let data = match mq_msg.content_type() {
            None => match serde_json::from_slice::<NetUlData>(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => data,
            },
            Some(_) => match msg::NetworkUlData::decode(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => NetUlData {
                    time: msg::ms_to_time(data.time),
                    network_addr: data.network_addr,
                    data: hex::encode(data.data),
                    extension: data
                        .extension
                        .as_ref()
                        .and_then(|ext| msg::bytes_to_json(ext).ok()),
                },
            },
        };
        {
            self.recv_uldata.lock().unwrap().push(Box::new(data));
            self.recv_content_types
                .lock()
                .unwrap()
                .push(mq_msg.content_type().map(|t| t.to_string()));
        }
        let _ = mq_msg.ack().await;
    }
}

#[async_trait]
impl MqEventHandler for TestDlDataResultHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, status: MqStatus) {
        if status == MqStatus::Connected {
            *self.status_connected.lock().unwrap() = true;
        }
    }
}

#[async_trait]
impl MqMessageHandler for TestDlDataResultHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, mq_msg: Box<dyn Message>) {
        let data = match mq_msg.content_type() {
            None => match serde_json::from_slice::<NetDlDataResult>(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => data,
            },
            Some(_) => match msg::DlDataResult::decode(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => NetDlDataResult {
                    data_id: data.data_id,
                    status: data.status,
                    message: data.message,
                },
            },
        };
        {
            self.recv_dldata_result.lock().unwrap().push(Box::new(data));
            self.recv_content_types
                .lock()
                .unwrap()
                .push(mq_msg.content_type().map(|t| t.to_string()));
        }
        let _ = mq_msg.ack().await;
    }
}

impl TestEncode for NetDlData {
    fn encode(&self, format: Format) -> Result<Vec<u8>, String> {
        match format {
            Format::Json => serde_json::to_vec(self).map_err(|e| e.to_string()),
            Format::Protobuf => Ok(msg::NetworkDlData {
                data_id: self.data_id.clone(),
                publish: msg::time_to_ms(self.publish.as_str()),
                expires_in: self.expires_in,
                network_addr: self.network_addr.clone(),
                data: hex::decode(self.data.as_str()).map_err(|e| e.to_string())?,
                extension: self.extension.as_ref().map(msg::json_to_bytes),
            }
            .encode_to_vec()),
        }
    }
}

impl TestEncode for SendNetCtrlMsg {
    fn encode(&self, format: Format) -> Result<Vec<u8>, String> {
        let addr = |v: &NetCtrlAddr| msg::NetworkCtrlAddr {
            network_addr: v.network_addr.clone(),
        };
        let addrs = |v: &NetCtrlAddrs| msg::NetworkCtrlAddrs {
            network_addrs: v.network_addrs.clone(),
        };
        let range = |v: &NetCtrlAddrRange| msg::NetworkCtrlAddrRange {
            start_addr: v.start_addr.clone(),
            end_addr: v.end_addr.clone(),
        };
        let (time, operation) = match self {
            SendNetCtrlMsg::AddDevice { time, new, .. } => {
                (time, msg::NetworkCtrlOp::AddDevice(addr(new)))
            }
            SendNetCtrlMsg::AddDeviceBulk { time, new, .. } => {
                (time, msg::NetworkCtrlOp::AddDeviceBulk(addrs(new)))
            }
            SendNetCtrlMsg::AddDeviceRange { time, new, .. } => {
                (time, msg::NetworkCtrlOp::AddDeviceRange(range(new)))
            }
            SendNetCtrlMsg::DelDevice { time, new, .. } => {
                (time, msg::NetworkCtrlOp::DelDevice(addr(new)))
            }
            SendNetCtrlMsg::DelDeviceBulk { time, new, .. } => {
                (time, msg::NetworkCtrlOp::DelDeviceBulk(addrs(new)))
            }
            SendNetCtrlMsg::DelDeviceRange { time, new, .. } => {
                (time, msg::NetworkCtrlOp::DelDeviceRange(range(new)))
            }
        };
        match format {
            Format::Json => serde_json::to_vec(self).map_err(|e| e.to_string()),
            Format::Protobuf => Ok(msg::NetworkCtrl {
                time: msg::time_to_ms(time.as_str()),
                operation: Some(operation),
            }
            .encode_to_vec()),
        }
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

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone());
    let handler = Arc::new(TestHandler::new());
    let mgr = NetworkMgr::new(conn_pool, &host_uri, opts, handler.clone())?;
    let mq_status = mgr.mq_status();
    state.net_mgrs = Some(vec![mgr.clone()]);

    expect(mgr.unit_id()).equals("unit_id")?;
    expect(mgr.unit_code()).equals("unit_code")?;
    expect(mgr.id()).equals("id_network")?;
    expect(mgr.name()).equals("code_network")?;
    // The queues are not connected right after creating the manager.
    let result = runtime.block_on(mgr.wait_ready(Duration::ZERO));
    expect(result.is_err()).equals(true)?;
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

    let opts = Options::new(
        "".to_string(),
        "".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .prefetch(Some(0))
    .shared_prefix(state.mqtt_shared_prefix.clone());
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs = Some(vec![mgr]);

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .prefetch(Some(0))
    .persistent(Some(false))
    .shared_prefix(state.mqtt_shared_prefix.clone());
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.net_mgrs.as_mut().unwrap().push(mgr);

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .prefetch(Some(1))
    .persistent(Some(true))
    .shared_prefix(state.mqtt_shared_prefix.clone());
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

    let opts = Options::new("".to_string(), "unit_code".to_string(), "", "");
    expect(NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options::new("unit_id".to_string(), "".to_string(), "", "");
    expect(NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options::new("unit_id".to_string(), "unit_code".to_string(), "", "");
    expect(NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id".to_string(),
        "",
    );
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

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .prefetch(Some(0))
    .shared_prefix(state.mqtt_shared_prefix.clone());
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;

    match runtime.block_on(async move { mgr.close().await }) {
        Err(e) => Err(format!("close with error: {}", e)),
        Ok(_) => Ok(()),
    }
}

/// Test sending uldata in JSON.
pub fn uldata(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_uldata(context, Format::Json)
}

/// Test sending uldata in protobuf.
pub fn uldata_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_uldata(context, Format::Protobuf)
}

/// Test sending uldata with wrong content.
pub fn uldata_wrong(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let conn_pool = state.mgr_conns.as_ref().unwrap();

    let host_uri = conn_host_uri(mq_engine)?;
    let mgr_handler = Arc::new(TestHandler::new());

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone());
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, mgr_handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    runtime.block_on(async move {
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let data = UlData {
            time: Timestamp::now(),
            network_addr: "".to_string(),
            data: vec![0],
            extension: None,
        };
        expect(mgr.send_uldata(&data).is_err()).equals(true)?;

        let data = UlData {
            time: Timestamp::now(),
            network_addr: "addr".to_string(),
            data: vec![0; 512 * 1024],
            extension: None,
        };
        // The message exceeds the maximum packet size of MQTT.
        if mq_engine == MqEngine::EMQX {
            match mgr.send_uldata(&data) {
                Err(e) => match e.downcast_ref::<GmqError>() {
                    Some(GmqError::PacketTooLarge) => (),
                    _ => return Err(format!("send too large uldata with wrong error: {}", e)),
                },
                Ok(()) => return Err("send too large uldata should error".to_string()),
            }
        }

        Ok(())
    })?;

    Ok(())
}

/// Test receiving dldata in JSON.
pub fn dldata(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata(context, Format::Json)
}

/// Test receiving dldata in protobuf.
pub fn dldata_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata(context, Format::Protobuf)
}

/// Test receiving dldata with wrong content.
pub fn dldata_wrong(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let conn_pool = state.mgr_conns.as_ref().unwrap();

    state.app_net_conn = Some(new_connection(runtime, mq_engine)?);
    let conn = state.app_net_conn.as_ref().unwrap();

    let host_uri = conn_host_uri(mq_engine)?;
    let mgr_handler = Arc::new(TestHandler::new());

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone());
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, mgr_handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.dldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.dldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        let mut status = queue.status_watch();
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

        if let Err(e) = queue.send_msg(vec![], MsgProps::new()).await {
            return Err(format!("send empty error: {}", e));
        }
        if let Err(e) = queue
            .send_msg(
                vec![0xff, 0xff],
                MsgProps::new().content_type(Some(msg::PROTOBUF)),
            )
            .await
        {
            return Err(format!("send wrong protobuf error: {}", e));
        }
        if let Err(e) = queue
            .send_msg(
                b"{}".to_vec(),
                MsgProps::new().content_type(Some("text/plain")),
            )
            .await
        {
            return Err(format!("send unknown content type error: {}", e));
        }

        let data = NetDlData {
            data_id: "1".to_string(),
            publish: "2022-20-29T11:45:00.000Z".to_string(),
            expires_in: 1000,
            network_addr: "addr1".to_string(),
            data: "00".to_string(),
            extension: None,
        };
        let payload = match serde_json::to_vec(&data) {
            Err(e) => return Err(format!("marshal pub error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send pub error: {}", e));
        }

        time::sleep(Duration::from_secs(1)).await;
        let count = { mgr_handler.recv_dldata.lock().unwrap().len() };
        expect(count).equals(0)
    })?;

    Ok(())
}

/// Test sending dldata-result in JSON.
pub fn dldata_result(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata_result(context, Format::Json)
}

/// Test sending dldata-result in protobuf.
pub fn dldata_result_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata_result(context, Format::Protobuf)
}

/// Test sending dldata-result with wrong content.
pub fn dldata_result_wrong(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let conn_pool = state.mgr_conns.as_ref().unwrap();

    let host_uri = conn_host_uri(mq_engine)?;
    let mgr_handler = Arc::new(TestHandler::new());

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone());
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, mgr_handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    runtime.block_on(async move {
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let data = DlDataResult {
            data_id: "".to_string(),
            status: 0,
            message: None,
        };
        expect(mgr.send_dldata_result(&data).is_err()).equals(true)?;

        let data = DlDataResult {
            data_id: "1".to_string(),
            status: 0,
            message: Some("a".repeat(1024 * 1024)),
        };
        // The message exceeds the maximum packet size of MQTT.
        if mq_engine == MqEngine::EMQX {
            match mgr.send_dldata_result(&data) {
                Err(e) => match e.downcast_ref::<GmqError>() {
                    Some(GmqError::PacketTooLarge) => (),
                    _ => {
                        return Err(format!(
                            "send too large dldata-result with wrong error: {}",
                            e
                        ));
                    }
                },
                Ok(()) => return Err("send too large dldata-result should error".to_string()),
            }
        }

        Ok(())
    })?;

    Ok(())
}

/// Test receiving ctrl in JSON.
pub fn ctrl(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_ctrl(context, Format::Json)
}

/// Test receiving ctrl in protobuf.
pub fn ctrl_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_ctrl(context, Format::Protobuf)
}

/// Test receiving ctrl with wrong content.
pub fn ctrl_wrong(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let conn_pool = state.mgr_conns.as_ref().unwrap();

    state.app_net_conn = Some(new_connection(runtime, mq_engine)?);
    let conn = state.app_net_conn.as_ref().unwrap();

    let host_uri = conn_host_uri(mq_engine)?;
    let mgr_handler = Arc::new(TestHandler::new());

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone());
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, mgr_handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.ctrl".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect ctrl queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.ctrl".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect ctrl queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        let mut status = queue.status_watch();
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

        if let Err(e) = queue.send_msg(vec![], MsgProps::new()).await {
            return Err(format!("send empty error: {}", e));
        }
        if let Err(e) = queue
            .send_msg(
                vec![0xff, 0xff],
                MsgProps::new().content_type(Some(msg::PROTOBUF)),
            )
            .await
        {
            return Err(format!("send wrong protobuf error: {}", e));
        }
        if let Err(e) = queue
            .send_msg(
                b"{}".to_vec(),
                MsgProps::new().content_type(Some("text/plain")),
            )
            .await
        {
            return Err(format!("send unknown content type error: {}", e));
        }
        let payload = msg::NetworkCtrl {
            time: 0,
            operation: None,
        }
        .encode_to_vec();
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(Some(msg::PROTOBUF)))
            .await
        {
            return Err(format!("send no operation error: {}", e));
        }

        let data = SendNetCtrlMsg::AddDevice {
            time: strings::time_str(&Timestamp::now()),
            operation: NetCtrlMsgOp::ADD_DEVICE_BULK.to_string(),
            new: NetCtrlAddr {
                network_addr: "addr5".to_string(),
            },
        };
        let payload = match serde_json::to_vec(&data) {
            Err(e) => return Err(format!("marshal data error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send data error: {}", e));
        }

        time::sleep(Duration::from_secs(1)).await;
        let count = { mgr_handler.recv_ctrl.lock().unwrap().len() };
        expect(count).equals(0)
    })?;

    Ok(())
}

/// To test sending uldata in the specified format.
fn test_uldata(context: &mut SpecContext<TestState>, format: Format) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let conn_pool = state.mgr_conns.as_ref().unwrap();

    state.app_net_conn = Some(new_connection(runtime, mq_engine)?);
    let conn = state.app_net_conn.as_ref().unwrap();

    let host_uri = conn_host_uri(mq_engine)?;
    let mgr_handler = Arc::new(TestHandler::new());

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone())
    .format(format);
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, mgr_handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let handler = TestUlDataHandler::new();
    let queue = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.uldata".to_string())
                    .is_recv(true)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(Arc::new(handler.clone()));
            queue_result.set_msg_handler(Arc::new(handler.clone()));
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.uldata".to_string())
                    .is_recv(true)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(Arc::new(handler.clone()));
            queue_result.set_msg_handler(Arc::new(handler.clone()));
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        let mut status = queue.status_watch();
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if !matches!(
            time::timeout(timeout, status.wait_for(|s| *s == MqStatus::Connected)).await,
            Ok(Ok(_))
        ) {
            return Err("recv queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let now = Timestamp::now();
        let mut ext = Map::<String, Value>::new();
        ext.insert("key".to_string(), Value::String("value".to_string()));
        let data1 = UlData {
            time: now,
            network_addr: "addr1".to_string(),
            data: vec![1],
            extension: Some(ext),
        };
        if let Err(e) = mgr.send_uldata(&data1) {
            return Err(format!("send data1 error: {}", e));
        }
        let data2 = UlData {
            time: (now + SignedDuration::from_nanos(1000000)),
            network_addr: "addr2".to_string(),
            // Longer than one chunk of the hexadecimal serializer.
            data: (0..=255u8).cycle().take(1500).collect(),
            extension: None,
        };
        if let Err(e) = mgr.send_uldata(&data2) {
            return Err(format!("send data2 error: {}", e));
        }

        let expect_count = 2;
        for _ in 0..WAIT_COUNT {
            let count = { handler.recv_uldata.lock().unwrap().len() };
            if count < expect_count {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        let count = { handler.recv_uldata.lock().unwrap().len() };
        if count < expect_count {
            return Err(format!("receive {}/{} data", count, expect_count));
        }

        for i in 0..expect_count {
            let data = match { handler.recv_uldata.lock().unwrap().pop() } {
                None => return Err(format!("only receive {}/{} data", i, expect_count)),
                Some(data) => data,
            };
            let network_addr = data.network_addr.as_str();
            if network_addr == "addr1" {
                expect(data.time).equals(strings::time_str(&data1.time))?;
                expect(data.data.as_str()).equals(hex::encode(&data1.data).as_str())?;
                expect(data.extension.as_ref()).equals(data1.extension.as_ref())?;
            } else if network_addr == "addr2" {
                expect(data.time).equals(strings::time_str(&data2.time))?;
                expect(data.data.as_str()).equals(hex::encode(&data2.data).as_str())?;
                expect(data.extension.as_ref()).equals(data2.extension.as_ref())?;
            } else {
                return Err(format!("receive wrong data {}", network_addr));
            }
        }

        let content_types = { handler.recv_content_types.lock().unwrap().clone() };
        for content_type in content_types.iter() {
            expect(content_type.as_deref()).equals(format.content_type())?;
        }

        Ok(())
    })?;

    Ok(())
}

/// To test receiving dldata in the specified format.
fn test_dldata(context: &mut SpecContext<TestState>, format: Format) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let conn_pool = state.mgr_conns.as_ref().unwrap();

    state.app_net_conn = Some(new_connection(runtime, mq_engine)?);
    let conn = state.app_net_conn.as_ref().unwrap();

    let host_uri = conn_host_uri(mq_engine)?;
    let mgr_handler = Arc::new(TestHandler::new());

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone())
    .format(format);
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, mgr_handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.dldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.dldata".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        let mut status = queue.status_watch();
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

        let now = Timestamp::now();
        let data1 = NetDlData {
            data_id: "1".to_string(),
            publish: strings::time_str(&now),
            expires_in: 1000,
            network_addr: "addr1".to_string(),
            data: "01".to_string(),
            extension: None,
        };
        let payload = match data1.encode(format) {
            Err(e) => return Err(format!("marshal data1 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data1 error: {}", e));
        }
        let mut ext = Map::<String, Value>::new();
        ext.insert("key".to_string(), Value::String("value".to_string()));
        let data2 = NetDlData {
            data_id: "2".to_string(),
            publish: strings::time_str(&(now + SignedDuration::from_nanos(1000000))),
            expires_in: 2000,
            network_addr: "addr2".to_string(),
            data: "02".to_string(),
            extension: Some(ext),
        };
        let payload = match data2.encode(format) {
            Err(e) => return Err(format!("marshal data2 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data2 error: {}", e));
        }
        let data3 = NetDlData {
            data_id: "3".to_string(),
            publish: strings::time_str(&(now + SignedDuration::from_nanos(2000000))),
            expires_in: 3000,
            network_addr: "addr3".to_string(),
            data: "03".to_string(),
            extension: None,
        };
        let payload = match data3.encode(format) {
            Err(e) => return Err(format!("marshal data3 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data3 error: {}", e));
        }

        // The handler NACKs the first message, and MQTT cannot requeue it.
        let expect_count = match mq_engine {
            MqEngine::RABBITMQ => 3,
            _ => 2,
        };
        for _ in 0..WAIT_COUNT {
            let count = { mgr_handler.recv_dldata.lock().unwrap().len() };
            if count < expect_count {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        let count = { mgr_handler.recv_dldata.lock().unwrap().len() };
        if count < expect_count {
            return Err(format!("receive {}/{} data", count, expect_count));
        }

        for i in 0..expect_count {
            let data = match { mgr_handler.recv_dldata.lock().unwrap().pop() } {
                None => return Err(format!("only receive {}/{} data", i, expect_count)),
                Some(data) => data,
            };
            let data_id = data.data_id.as_str();
            if data_id == "1" {
                expect(mq_engine).equals(MqEngine::RABBITMQ)?;
                expect(data.publish.as_millisecond()).equals(now.as_millisecond())?;
                expect(data.expires_in).equals(data1.expires_in)?;
                expect(data.network_addr.as_str()).equals(data1.network_addr.as_str())?;
                expect(hex::encode(data.data).as_str()).equals(data1.data.as_str())?;
                expect(data.extension.as_ref()).equals(data1.extension.as_ref())?;
            } else if data_id == "2" {
                expect(data.publish.as_millisecond()).equals(now.as_millisecond() + 1)?;
                expect(data.expires_in).equals(data2.expires_in)?;
                expect(data.network_addr.as_str()).equals(data2.network_addr.as_str())?;
                expect(hex::encode(data.data).as_str()).equals(data2.data.as_str())?;
                expect(data.extension.as_ref()).equals(data2.extension.as_ref())?;
            } else if data_id == "3" {
                expect(data.publish.as_millisecond()).equals(now.as_millisecond() + 2)?;
                expect(data.expires_in).equals(data3.expires_in)?;
                expect(data.network_addr.as_str()).equals(data3.network_addr.as_str())?;
                expect(hex::encode(data.data).as_str()).equals(data3.data.as_str())?;
                expect(data.extension.as_ref()).equals(data3.extension.as_ref())?;
            } else {
                return Err(format!("receive wrong data {}", data_id));
            }
        }

        Ok(())
    })?;

    Ok(())
}

/// To test sending dldata-result in the specified format.
fn test_dldata_result(context: &mut SpecContext<TestState>, format: Format) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let conn_pool = state.mgr_conns.as_ref().unwrap();

    state.app_net_conn = Some(new_connection(runtime, mq_engine)?);
    let conn = state.app_net_conn.as_ref().unwrap();

    let host_uri = conn_host_uri(mq_engine)?;
    let mgr_handler = Arc::new(TestHandler::new());

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone())
    .format(format);
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, mgr_handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let handler = TestDlDataResultHandler::new();
    let queue = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.network.unit_code.code_network.dldata-result".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(Arc::new(handler.clone()));
            queue_result.set_msg_handler(Arc::new(handler.clone()));
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.network.unit_code.code_network.dldata-result".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(Arc::new(handler.clone()));
            queue_result.set_msg_handler(Arc::new(handler.clone()));
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        let mut status = queue.status_watch();
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if !matches!(
            time::timeout(timeout, status.wait_for(|s| *s == MqStatus::Connected)).await,
            Ok(Ok(_))
        ) {
            return Err("recv queue not connected".to_string());
        }
        let timeout = Duration::from_millis(WAIT_COUNT as u64 * WAIT_TICK as u64);
        if mgr.wait_ready(timeout).await.is_err() {
            return Err("manager not ready".to_string());
        }

        let mut ext = Map::<String, Value>::new();
        ext.insert("key".to_string(), Value::String("value".to_string()));
        let data1 = DlDataResult {
            data_id: "1".to_string(),
            status: -1,
            message: None,
        };
        if let Err(e) = mgr.send_dldata_result(&data1) {
            return Err(format!("send data1 error: {}", e));
        }
        let data2 = DlDataResult {
            data_id: "2".to_string(),
            status: 1,
            message: Some("error".to_string()),
        };
        if let Err(e) = mgr.send_dldata_result(&data2) {
            return Err(format!("send data2 error: {}", e));
        }

        let expect_count = 2;
        for _ in 0..WAIT_COUNT {
            let count = { handler.recv_dldata_result.lock().unwrap().len() };
            if count < expect_count {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        let count = { handler.recv_dldata_result.lock().unwrap().len() };
        if count < expect_count {
            return Err(format!("receive {}/{} data", count, expect_count));
        }

        for i in 0..expect_count {
            let data = match { handler.recv_dldata_result.lock().unwrap().pop() } {
                None => return Err(format!("only receive {}/{} data", i, expect_count)),
                Some(data) => data,
            };
            let data_id = data.data_id.as_str();
            if data_id == "1" {
                expect(data.status).equals(data1.status)?;
                expect(data.message.as_ref()).equals(data1.message.as_ref())?;
            } else if data_id == "2" {
                expect(data.status).equals(data2.status)?;
                expect(data.message.as_ref()).equals(data2.message.as_ref())?;
            } else {
                return Err(format!("receive wrong data {}", data_id));
            }
        }

        let content_types = { handler.recv_content_types.lock().unwrap().clone() };
        for content_type in content_types.iter() {
            expect(content_type.as_deref()).equals(format.content_type())?;
        }

        Ok(())
    })?;

    Ok(())
}

/// To test receiving ctrl in the specified format.
fn test_ctrl(context: &mut SpecContext<TestState>, format: Format) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let mq_engine = state.mq_engine.as_ref().unwrap().as_str();
    let conn_pool = state.mgr_conns.as_ref().unwrap();

    state.app_net_conn = Some(new_connection(runtime, mq_engine)?);
    let conn = state.app_net_conn.as_ref().unwrap();

    let host_uri = conn_host_uri(mq_engine)?;
    let mgr_handler = Arc::new(TestHandler::new());

    let opts = Options::new(
        "unit_id".to_string(),
        "unit_code".to_string(),
        "id_network".to_string(),
        "code_network".to_string(),
    )
    .shared_prefix(state.mqtt_shared_prefix.clone())
    .format(format);
    let mgr = NetworkMgr::new(conn_pool.clone(), &host_uri, opts, mgr_handler.clone())?;
    state.net_mgrs = Some(vec![mgr.clone()]);

    let queue = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new("broker.network.unit_code.code_network.ctrl".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect ctrl queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new("broker.network.unit_code.code_network.ctrl".to_string())
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false),
                conn,
            );
            let mut queue_result = Queue::new(opts)?;
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect ctrl queue error: {}", e));
            }
            queue_result
        }
    };

    runtime.block_on(async move {
        let mut status = queue.status_watch();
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

        let now_str = strings::time_str(&Timestamp::now());
        let data1 = SendNetCtrlMsg::AddDevice {
            time: now_str.clone(),
            operation: NetCtrlMsgOp::ADD_DEVICE.to_string(),
            new: NetCtrlAddr {
                network_addr: "addr1".to_string(),
            },
        };
        let payload = match data1.encode(format) {
            Err(e) => return Err(format!("marshal data1 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data1 error: {}", e));
        }
        let data2 = SendNetCtrlMsg::AddDeviceBulk {
            time: now_str.clone(),
            operation: NetCtrlMsgOp::ADD_DEVICE_BULK.to_string(),
            new: NetCtrlAddrs {
                network_addrs: vec!["addr2".to_string()],
            },
        };
        let payload = match data2.encode(format) {
            Err(e) => return Err(format!("marshal data2 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data2 error: {}", e));
        }
        let data3 = SendNetCtrlMsg::AddDeviceRange {
            time: now_str.clone(),
            operation: NetCtrlMsgOp::ADD_DEVICE_RANGE.to_string(),
            new: NetCtrlAddrRange {
                start_addr: "0001".to_string(),
                end_addr: "0002".to_string(),
            },
        };
        let payload = match data3.encode(format) {
            Err(e) => return Err(format!("marshal data3 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data3 error: {}", e));
        }
        let data4 = SendNetCtrlMsg::DelDevice {
            time: now_str.clone(),
            operation: NetCtrlMsgOp::DEL_DEVICE.to_string(),
            new: NetCtrlAddr {
                network_addr: "addr4".to_string(),
            },
        };
        let payload = match data4.encode(format) {
            Err(e) => return Err(format!("marshal data4 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data4 error: {}", e));
        }
        let data5 = SendNetCtrlMsg::DelDeviceBulk {
            time: now_str.clone(),
            operation: NetCtrlMsgOp::DEL_DEVICE_BULK.to_string(),
            new: NetCtrlAddrs {
                network_addrs: vec!["addr5".to_string()],
            },
        };
        let payload = match data5.encode(format) {
            Err(e) => return Err(format!("marshal data5 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data5 error: {}", e));
        }
        let data6 = SendNetCtrlMsg::DelDeviceRange {
            time: now_str.clone(),
            operation: NetCtrlMsgOp::DEL_DEVICE_RANGE.to_string(),
            new: NetCtrlAddrRange {
                start_addr: "0003".to_string(),
                end_addr: "0004".to_string(),
            },
        };
        let payload = match data6.encode(format) {
            Err(e) => return Err(format!("marshal data6 error: {}", e)),
            Ok(payload) => payload,
        };
        if let Err(e) = queue
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send data6 error: {}", e));
        }

        let expect_count = 6;
        for _ in 0..WAIT_COUNT {
            let count = { mgr_handler.recv_ctrl.lock().unwrap().len() };
            if count < expect_count {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        let count = { mgr_handler.recv_ctrl.lock().unwrap().len() };
        if count < expect_count {
            return Err(format!("receive {}/{} data", count, expect_count));
        }

        let mut recv_dev_add = false;
        let mut recv_dev_add_bulk = false;
        let mut recv_dev_add_range = false;
        let mut recv_dev_del = false;
        let mut recv_dev_del_bulk = false;
        let mut recv_dev_del_range = false;
        for i in 0..expect_count {
            let data = match { mgr_handler.recv_ctrl.lock().unwrap().pop() } {
                None => return Err(format!("only receive {}/{} data", i, expect_count)),
                Some(data) => data,
            };
            match data.as_ref() {
                NetworkCtrlMsg::AddDevice { time, new } => {
                    expect(strings::time_str(&time).as_str()).to_equal(now_str.as_str())?;
                    expect(new.network_addr.as_str()).to_equal("addr1")?;
                    recv_dev_add = true;
                }
                NetworkCtrlMsg::AddDeviceBulk { time, new } => {
                    expect(strings::time_str(&time).as_str()).to_equal(now_str.as_str())?;
                    expect(new.network_addrs.len()).to_equal(1)?;
                    expect(new.network_addrs[0].as_str()).to_equal("addr2")?;
                    recv_dev_add_bulk = true;
                }
                NetworkCtrlMsg::AddDeviceRange { time, new } => {
                    expect(strings::time_str(&time).as_str()).to_equal(now_str.as_str())?;
                    expect(new.start_addr.as_str()).to_equal("0001")?;
                    expect(new.end_addr.as_str()).to_equal("0002")?;
                    recv_dev_add_range = true;
                }
                NetworkCtrlMsg::DelDevice { time, new } => {
                    expect(strings::time_str(&time).as_str()).to_equal(now_str.as_str())?;
                    expect(new.network_addr.as_str()).to_equal("addr4")?;
                    recv_dev_del = true;
                }
                NetworkCtrlMsg::DelDeviceBulk { time, new } => {
                    expect(strings::time_str(&time).as_str()).to_equal(now_str.as_str())?;
                    expect(new.network_addrs.len()).to_equal(1)?;
                    expect(new.network_addrs[0].as_str()).to_equal("addr5")?;
                    recv_dev_del_bulk = true;
                }
                NetworkCtrlMsg::DelDeviceRange { time, new } => {
                    expect(strings::time_str(&time).as_str()).to_equal(now_str.as_str())?;
                    expect(new.start_addr.as_str()).to_equal("0003")?;
                    expect(new.end_addr.as_str()).to_equal("0004")?;
                    recv_dev_del_range = true;
                }
            }
        }
        expect(
            recv_dev_add
                && recv_dev_add_bulk
                && recv_dev_add_range
                && recv_dev_del
                && recv_dev_del_bulk
                && recv_dev_del_range,
        )
        .to_equal(true)?;

        Ok(())
    })?;

    Ok(())
}
