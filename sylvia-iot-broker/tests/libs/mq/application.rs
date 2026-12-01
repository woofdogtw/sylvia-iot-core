use std::{
    collections::HashMap,
    error::Error as StdError,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use laboratory::{SpecContext, expect};
use serde::{self, Deserialize, Serialize};
use serde_json::{self, Map, Value};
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
    application::{ApplicationMgr, DlData, DlDataResp, DlDataResult, EventHandler, UlData},
    msg::{self, Format, Message as _},
};

use super::{STATE, new_connection};
use crate::{TestState, WAIT_COUNT, WAIT_TICK, libs::libs::conn_host_uri};

/// Downlink data from application to broker.
#[derive(Debug, Default, Serialize)]
pub struct AppDlData {
    #[serde(rename = "correlationId")]
    pub correlation_id: String,
    #[serde(rename = "deviceId", skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(rename = "networkCode", skip_serializing_if = "Option::is_none")]
    pub network_code: Option<String>,
    #[serde(rename = "networkAddr", skip_serializing_if = "Option::is_none")]
    pub network_addr: Option<String>,
    pub data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension: Option<Map<String, Value>>,
}

/// Uplink data.
#[derive(Debug, Deserialize)]
pub struct AppUlData {
    #[serde(rename = "dataId")]
    pub data_id: String,
    pub time: String,
    #[serde(rename = "pub")]
    pub publish: String,
    #[serde(rename = "deviceId")]
    pub device_id: String,
    #[serde(rename = "networkId")]
    pub network_id: String,
    #[serde(rename = "networkCode")]
    pub network_code: String,
    #[serde(rename = "networkAddr")]
    pub network_addr: String,
    #[serde(rename = "isPublic")]
    pub is_public: bool,
    pub profile: String,
    pub data: String,
    pub extension: Option<Map<String, Value>>,
}

/// Downlink data response for [`DlData`].
#[derive(Debug, Deserialize)]
pub struct AppDlDataResp {
    #[serde(rename = "correlationId")]
    pub correlation_id: String,
    #[serde(rename = "dataId")]
    pub data_id: Option<String>,
    pub error: Option<String>,
    pub message: Option<String>,
}

/// Downlink data result.
#[derive(Debug, Deserialize)]
pub struct AppDlDataResult {
    #[serde(rename = "dataId")]
    pub data_id: String,
    pub status: i32,
    pub message: Option<String>,
}

struct TestHandler {
    // Use Mutex to implement interior mutability.
    status_changed: Arc<Mutex<bool>>,
    recv_dldata: Arc<Mutex<Vec<Box<DlData>>>>,
}

struct TestUlDataHandler {
    // Use Mutex to implement interior mutability.
    status_connected: Arc<Mutex<bool>>,
    recv_uldata: Arc<Mutex<Vec<Box<UlData>>>>,
    recv_content_types: Arc<Mutex<Vec<Option<String>>>>,
}

struct TestDlDataRespHandler {
    // Use Mutex to implement interior mutability.
    status_connected: Arc<Mutex<bool>>,
    recv_data_resp: Arc<Mutex<Vec<Box<DlDataResp>>>>,
    recv_content_types: Arc<Mutex<Vec<Option<String>>>>,
}

struct TestDlDataResultHandler {
    // Use Mutex to implement interior mutability.
    status_connected: Arc<Mutex<bool>>,
    recv_data_result: Arc<Mutex<Vec<Box<DlDataResult>>>>,
    recv_content_types: Arc<Mutex<Vec<Option<String>>>>,
}

impl TestHandler {
    fn new() -> Self {
        TestHandler {
            status_changed: Arc::new(Mutex::new(false)),
            recv_dldata: Arc::new(Mutex::new(vec![])),
        }
    }
}

#[async_trait]
impl EventHandler for TestHandler {
    async fn on_status_change(&self, _mgr: &ApplicationMgr, _status: MgrStatus) {
        *self.status_changed.lock().unwrap() = true;
    }

    async fn on_dldata(
        &self,
        _mgr: &ApplicationMgr,
        data: Box<DlData>,
    ) -> Result<Box<DlDataResp>, ()> {
        let correlation_id = data.correlation_id.clone();
        let count;
        {
            let mut mutex = self.recv_dldata.lock().unwrap();
            count = mutex.len();
            mutex.push(data);
        }
        if count == 0 {
            Err(())
        } else if count == 1 {
            if correlation_id.as_str() == "1" {
                Ok(Box::new(DlDataResp {
                    correlation_id: correlation_id.clone(),
                    data_id: Some(correlation_id.clone()),
                    ..Default::default()
                }))
            } else {
                Ok(Box::new(DlDataResp {
                    correlation_id: correlation_id.clone(),
                    error: Some(correlation_id.clone()),
                    message: Some(format!("message {}", correlation_id.clone())),
                    ..Default::default()
                }))
            }
        } else {
            if correlation_id.as_str() == "1" {
                Ok(Box::new(DlDataResp {
                    correlation_id: correlation_id.clone(),
                    data_id: Some(correlation_id.clone()),
                    ..Default::default()
                }))
            } else {
                Ok(Box::new(DlDataResp {
                    correlation_id: correlation_id.clone(),
                    error: Some(correlation_id.clone()),
                    message: Some(format!("message {}", correlation_id.clone())),
                    ..Default::default()
                }))
            }
        }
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

impl TestDlDataRespHandler {
    fn new() -> Self {
        TestDlDataRespHandler {
            status_connected: Arc::new(Mutex::new(false)),
            recv_data_resp: Arc::new(Mutex::new(vec![])),
            recv_content_types: Arc::new(Mutex::new(vec![])),
        }
    }
}

impl TestDlDataResultHandler {
    fn new() -> Self {
        TestDlDataResultHandler {
            status_connected: Arc::new(Mutex::new(false)),
            recv_data_result: Arc::new(Mutex::new(vec![])),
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
            None => match serde_json::from_slice::<AppUlData>(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => UlData {
                    data_id: data.data_id,
                    time: msg::time_to_ms(data.time.as_str()),
                    publish: msg::time_to_ms(data.publish.as_str()),
                    device_id: data.device_id,
                    network_id: data.network_id,
                    network_code: data.network_code,
                    network_addr: data.network_addr,
                    is_public: data.is_public,
                    profile: data.profile,
                    data: match hex::decode(data.data.as_str()) {
                        Err(_) => return,
                        Ok(data) => data,
                    },
                    extension: data.extension.as_ref().map(msg::json_to_bytes),
                },
            },
            Some(_) => match UlData::decode(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => data,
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
impl MqEventHandler for TestDlDataRespHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, status: MqStatus) {
        if status == MqStatus::Connected {
            *self.status_connected.lock().unwrap() = true;
        }
    }
}

#[async_trait]
impl MqMessageHandler for TestDlDataRespHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, mq_msg: Box<dyn Message>) {
        let data = match mq_msg.content_type() {
            None => match serde_json::from_slice::<AppDlDataResp>(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => DlDataResp {
                    correlation_id: data.correlation_id,
                    data_id: data.data_id,
                    error: data.error,
                    message: data.message,
                },
            },
            Some(_) => match DlDataResp::decode(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => data,
            },
        };
        {
            self.recv_data_resp.lock().unwrap().push(Box::new(data));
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
            None => match serde_json::from_slice::<AppDlDataResult>(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => DlDataResult {
                    data_id: data.data_id,
                    status: data.status,
                    message: data.message,
                },
            },
            Some(_) => match DlDataResult::decode(mq_msg.payload()) {
                Err(_) => return,
                Ok(data) => data,
            },
        };
        {
            self.recv_data_result.lock().unwrap().push(Box::new(data));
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
    let handler = Arc::new(TestHandler::new());

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool, &host_uri, opts, handler.clone())?;
    let status = mgr.status();
    let mq_status = mgr.mq_status();
    state.app_mgrs = Some(vec![mgr.clone()]);

    expect(mgr.unit_id()).equals("unit_id")?;
    expect(mgr.unit_code()).equals("unit_code")?;
    expect(mgr.id()).equals("id_application")?;
    expect(mgr.name()).equals("code_application")?;
    // The queues are not connected right after creating the manager.
    let result = runtime.block_on(mgr.wait_ready(Duration::ZERO));
    expect(result.is_err()).equals(true)?;
    expect(status == MgrStatus::NotReady).equals(true)?;
    expect(mq_status.ctrl == MqStatus::Closed).equals(true)?;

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
    expect(mq_status.dldata_resp == MqStatus::Connected).equals(true)?;
    expect(mq_status.dldata_result == MqStatus::Connected).equals(true)?;
    expect(mq_status.ctrl == MqStatus::Closed).equals(true)?;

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
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: Some(0),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.app_mgrs = Some(vec![mgr]);

    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: Some(1),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.app_mgrs.as_mut().unwrap().push(mgr);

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
        ..Default::default()
    };
    expect(ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options {
        unit_id: "".to_string(),
        unit_code: "unit_code".to_string(),
        ..Default::default()
    };
    expect(ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "".to_string(),
        ..Default::default()
    };
    expect(ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        ..Default::default()
    };
    expect(ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
        .equals(true)?;
    let opts = Options {
        unit_id: "unit_id".to_string(),
        unit_code: "unit_code".to_string(),
        id: "id".to_string(),
        ..Default::default()
    };
    expect(ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone()).is_err())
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
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: Some(0),
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;

    match runtime.block_on(async move { mgr.close().await }) {
        Err(e) => Err(format!("close with error: {}", e)),
        Ok(_) => Ok(()),
    }
}

/// Test generating uldata in JSON.
pub fn uldata(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_uldata(context, Format::Json)
}

/// Test generating uldata in protobuf.
pub fn uldata_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_uldata(context, Format::Protobuf)
}

/// Test receiving dldata and test dldata-resp in JSON.
pub fn dldata(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata(context, Format::Json)
}

/// Test receiving dldata and test dldata-resp in protobuf.
pub fn dldata_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata(context, Format::Protobuf)
}

/// Test dldata with wrong parameters.
pub fn dldata_wrong(context: &mut SpecContext<TestState>) -> Result<(), String> {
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
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.app_mgrs = Some(vec![mgr.clone()]);

    let queue_handler = Arc::new(TestDlDataRespHandler::new());
    let (queue_send, _queue_resp) = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }

            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata-resp".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_resp = Queue::new(opts)?;
            queue_resp.set_handler(queue_handler.clone());
            queue_resp.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_resp.connect() {
                return Err(format!("connect dldata-resp queue error: {}", e));
            }
            (queue_send, queue_resp)
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }

            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata-resp".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_resp = Queue::new(opts)?;
            queue_resp.set_handler(queue_handler.clone());
            queue_resp.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_resp.connect() {
                return Err(format!("connect dldata-resp queue error: {}", e));
            }
            (queue_send, queue_resp)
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

        if let Err(e) = queue_send
            .send_msg("{}".as_bytes().to_vec(), MsgProps::new())
            .await
        {
            return Err(format!("send DlData 0 error: {}", e));
        }
        let send_data1 = AppDlData {
            correlation_id: "".to_string(),
            data: "".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data1) {
            Err(e) => return Err(format!("generate payload 1 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 1 error: {}", e));
        }
        let send_data2 = AppDlData {
            correlation_id: "2".to_string(),
            data: "".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data2) {
            Err(e) => return Err(format!("generate payload 2 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 2 error: {}", e));
        }
        let send_data3 = AppDlData {
            correlation_id: "3".to_string(),
            device_id: Some("".to_string()),
            data: "".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data3) {
            Err(e) => return Err(format!("generate payload 3 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 3 error: {}", e));
        }
        let send_data4 = AppDlData {
            correlation_id: "4".to_string(),
            network_code: Some("".to_string()),
            network_addr: Some("addr".to_string()),
            data: "".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data4) {
            Err(e) => return Err(format!("generate payload 4 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 4 error: {}", e));
        }
        let send_data5 = AppDlData {
            correlation_id: "5".to_string(),
            network_code: Some("code".to_string()),
            network_addr: Some("".to_string()),
            data: "".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data5) {
            Err(e) => return Err(format!("generate payload 5 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 5 error: {}", e));
        }
        let send_data6 = AppDlData {
            correlation_id: "6".to_string(),
            network_code: Some("code".to_string()),
            data: "".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data6) {
            Err(e) => return Err(format!("generate payload 6 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 6 error: {}", e));
        }
        let send_data7 = AppDlData {
            correlation_id: "7".to_string(),
            network_code: Some("code".to_string()),
            network_addr: Some("addr".to_string()),
            data: "zz".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data7) {
            Err(e) => return Err(format!("generate payload 7 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 7 error: {}", e));
        }
        let send_data8 = AppDlData {
            correlation_id: "8".to_string(),
            network_code: Some("code".to_string()),
            network_addr: Some("addr".to_string()),
            data: "00".repeat(MAX_DATA_MSG_SIZE / 2),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data8) {
            Err(e) => return Err(format!("generate payload 8 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 8 error: {}", e));
        }
        let send_data9 = AppDlData {
            correlation_id: "9".to_string(),
            device_id: Some("a\0b".to_string()),
            data: "00".to_string(),
            ..Default::default()
        };
        let payload = match serde_json::to_vec(&send_data9) {
            Err(e) => return Err(format!("generate payload 9 error: {}", e)),
            Ok(data) => data,
        };
        if let Err(e) = queue_send.send_msg(payload, MsgProps::new()).await {
            return Err(format!("send DlData 9 error: {}", e));
        }

        for _ in 0..WAIT_COUNT {
            if queue_handler.recv_data_resp.lock().unwrap().len() < 10 {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        if queue_handler.recv_data_resp.lock().unwrap().len() < 10 {
            return Err(format!(
                "receive {} dldata-resp",
                queue_handler.recv_data_resp.lock().unwrap().len()
            ));
        }

        for i in 0..10 {
            let resp = { queue_handler.recv_data_resp.lock().unwrap().pop() };
            match resp {
                None => return Err(format!("only receive {}/10 data", i)),
                Some(resp) => expect(resp.error).equals(Some("err_param".to_string()))?,
            }
        }
        expect_content_types(&queue_handler.recv_content_types, Format::Json)?;

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// Test protobuf dldata with wrong parameters and unknown content type.
pub fn dldata_wrong_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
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
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.app_mgrs = Some(vec![mgr.clone()]);

    let queue_handler = Arc::new(TestDlDataRespHandler::new());
    let (queue_send, _queue_resp) = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }

            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata-resp".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_resp = Queue::new(opts)?;
            queue_resp.set_handler(queue_handler.clone());
            queue_resp.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_resp.connect() {
                return Err(format!("connect dldata-resp queue error: {}", e));
            }
            (queue_send, queue_resp)
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }

            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata-resp".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_resp = Queue::new(opts)?;
            queue_resp.set_handler(queue_handler.clone());
            queue_resp.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_resp.connect() {
                return Err(format!("connect dldata-resp queue error: {}", e));
            }
            (queue_send, queue_resp)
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

        // Unknown content type messages are dropped without responses.
        let data = DlData {
            correlation_id: "0".to_string(),
            device_id: Some("device".to_string()),
            ..Default::default()
        };
        if let Err(e) = queue_send
            .send_msg(
                data.encode_to_vec(),
                MsgProps::new().content_type(Some("text/plain")),
            )
            .await
        {
            return Err(format!("send DlData 0 error: {}", e));
        }
        let mut payloads = vec![vec![0xff, 0xff]];
        let datas = vec![
            DlData {
                correlation_id: "".to_string(),
                device_id: Some("device".to_string()),
                ..Default::default()
            },
            DlData {
                correlation_id: "2".to_string(),
                device_id: Some("a\0b".to_string()),
                ..Default::default()
            },
            DlData {
                correlation_id: "3".to_string(),
                device_id: Some("device".to_string()),
                extension: Some(b"{\"key\":\"a\\u0000b\"}".to_vec()),
                ..Default::default()
            },
            DlData {
                correlation_id: "4".to_string(),
                device_id: Some("device".to_string()),
                extension: Some(b"[]".to_vec()),
                ..Default::default()
            },
            DlData {
                correlation_id: "5".to_string(),
                network_code: Some("code".to_string()),
                network_addr: Some("addr".to_string()),
                data: vec![0; MAX_DATA_MSG_SIZE / 2],
                ..Default::default()
            },
        ];
        for data in datas.iter() {
            payloads.push(data.encode_to_vec());
        }
        let count = payloads.len();
        for (i, payload) in payloads.into_iter().enumerate() {
            if let Err(e) = queue_send
                .send_msg(payload, MsgProps::new().content_type(Some(msg::PROTOBUF)))
                .await
            {
                return Err(format!("send DlData {} error: {}", i + 1, e));
            }
        }

        for _ in 0..WAIT_COUNT {
            if queue_handler.recv_data_resp.lock().unwrap().len() >= count {
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        let resps = { queue_handler.recv_data_resp.lock().unwrap().clone() };
        if resps.len() != count {
            return Err(format!("receive {}/{} dldata-resp", resps.len(), count));
        }
        for resp in resps.iter() {
            expect(resp.correlation_id.as_str()).to_not_equal("0")?;
            expect(resp.error.as_deref()).equals(Some("err_param"))?;
        }
        expect(handler.recv_dldata.lock().unwrap().len()).equals(0)?;
        expect_content_types(&queue_handler.recv_content_types, Format::Protobuf)?;

        if let Err(e) = mgr.close().await {
            return Err(format!("close manager error: {}", e));
        }
        Ok(())
    })?;
    Ok(())
}

/// Test generating dldata-result in JSON.
pub fn dldata_result(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata_result(context, Format::Json)
}

/// Test generating dldata-result in protobuf.
pub fn dldata_result_protobuf(context: &mut SpecContext<TestState>) -> Result<(), String> {
    test_dldata_result(context, Format::Protobuf)
}

/// Test changing the format of uldata while the manager is running.
pub fn uldata_switch_format(context: &mut SpecContext<TestState>) -> Result<(), String> {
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
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format: Format::Json,
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.app_mgrs = Some(vec![mgr.clone()]);

    let queue_handler = Arc::new(TestUlDataHandler::new());
    let _queue_result = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.uldata".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.uldata".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect uldata queue error: {}", e));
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
            let data = UlData {
                data_id: (i + 1).to_string(),
                time: 1000 + i as i64,
                publish: 2000 + i as i64,
                device_id: "device_id".to_string(),
                network_id: "network_id".to_string(),
                network_code: "network_code".to_string(),
                network_addr: "network_addr".to_string(),
                data: vec![i as u8],
                ..Default::default()
            };
            if let Err(e) = mgr.send_uldata(&data) {
                return Err(format!("send data {} error: {}", i + 1, e));
            }
            sent.push((data, format));
        }

        for _ in 0..WAIT_COUNT {
            if queue_handler.recv_uldata.lock().unwrap().len() >= sent.len() {
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        let recv = { queue_handler.recv_uldata.lock().unwrap().clone() };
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

/// To test generating uldata in the specified format.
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
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format,
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    expect(mgr.format()).equals(format)?;
    state.app_mgrs = Some(vec![mgr.clone()]);

    let queue_handler = Arc::new(TestUlDataHandler::new());
    let _queue_result = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.uldata".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect uldata queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.uldata".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect uldata queue error: {}", e));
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

        let data1 = UlData {
            data_id: "1".to_string(),
            time: 1000,
            publish: 1001,
            device_id: "device_id1".to_string(),
            network_id: "network_id1".to_string(),
            network_code: "network_code1".to_string(),
            network_addr: "network_addr1".to_string(),
            is_public: true,
            profile: "".to_string(),
            data: vec![0xda, 0x01],
            extension: None,
        };
        if let Err(e) = mgr.send_uldata(&data1) {
            return Err(format!("send data1 error: {}", e));
        }
        let mut ext = Map::<String, Value>::new();
        ext.insert("key".to_string(), Value::String("value".to_string()));
        let data2 = UlData {
            data_id: "2".to_string(),
            time: 2000,
            publish: 2001,
            device_id: "device_id2".to_string(),
            network_id: "network_id2".to_string(),
            network_code: "network_code2".to_string(),
            network_addr: "network_addr2".to_string(),
            is_public: false,
            profile: "profile".to_string(),
            data: vec![0xda, 0x02],
            extension: Some(msg::json_to_bytes(&ext)),
        };
        if let Err(e) = mgr.send_uldata(&data2) {
            return Err(format!("send data2 error: {}", e));
        }
        let data3 = UlData {
            data_id: "3".to_string(),
            time: 3000,
            publish: 3001,
            device_id: "device_id3".to_string(),
            network_id: "network_id3".to_string(),
            network_code: "network_code3".to_string(),
            network_addr: "network_addr3".to_string(),
            is_public: true,
            profile: "".to_string(),
            data: vec![],
            extension: None,
        };
        if let Err(e) = mgr.send_uldata(&data3) {
            return Err(format!("send data3 error: {}", e));
        }

        for _ in 0..WAIT_COUNT {
            if queue_handler.recv_uldata.lock().unwrap().len() < 3 {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        if queue_handler.recv_uldata.lock().unwrap().len() < 3 {
            return Err(format!(
                "receive {}/3 data",
                queue_handler.recv_uldata.lock().unwrap().len()
            ));
        }

        for i in 0..3 {
            let data = match { queue_handler.recv_uldata.lock().unwrap().pop() } {
                None => return Err(format!("only receive {}/3 data", i)),
                Some(data) => data,
            };
            match data.data_id.as_str() {
                "1" => expect(data.as_ref()).equals(&data1)?,
                "2" => expect(data.as_ref()).equals(&data2)?,
                "3" => expect(data.as_ref()).equals(&data3)?,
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

/// To test receiving dldata and dldata-resp in the specified format.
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
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format,
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    state.app_mgrs = Some(vec![mgr.clone()]);

    let recv_dldata_count;
    let recv_dldata_resp_count;
    let queue_handler = Arc::new(TestDlDataRespHandler::new());
    let (queue_send, _queue_resp) = match conn {
        Connection::Amqp(conn, _) => {
            recv_dldata_count = 3;
            recv_dldata_resp_count = 2;
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }

            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata-resp".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_resp = Queue::new(opts)?;
            queue_resp.set_handler(queue_handler.clone());
            queue_resp.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_resp.connect() {
                return Err(format!("connect dldata-resp queue error: {}", e));
            }
            (queue_send, queue_resp)
        }
        Connection::Mqtt(conn, _) => {
            recv_dldata_count = 2;
            recv_dldata_resp_count = 1;
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata".to_string(),
                )
                .is_recv(false)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_send = Queue::new(opts)?;
            if let Err(e) = queue_send.connect() {
                return Err(format!("connect dldata queue error: {}", e));
            }

            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata-resp".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_resp = Queue::new(opts)?;
            queue_resp.set_handler(queue_handler.clone());
            queue_resp.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_resp.connect() {
                return Err(format!("connect dldata-resp queue error: {}", e));
            }
            (queue_send, queue_resp)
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

        let mut ext = Map::<String, Value>::new();
        ext.insert("key".to_string(), Value::String("value".to_string()));
        let send_data1 = DlData {
            correlation_id: "1".to_string(),
            device_id: Some("device1".to_string()),
            data: vec![0xda, 0x01],
            extension: Some(msg::json_to_bytes(&ext)),
            ..Default::default()
        };
        let payload = encode_dldata(&send_data1, format)?;
        if let Err(e) = queue_send
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send DlData 1 error: {}", e));
        }
        let send_data2 = DlData {
            correlation_id: "2".to_string(),
            network_code: Some("code".to_string()),
            network_addr: Some("addr2".to_string()),
            data: vec![0xda, 0x02],
            extension: None,
            ..Default::default()
        };
        let payload = encode_dldata(&send_data2, format)?;
        if let Err(e) = queue_send
            .send_msg(payload, MsgProps::new().content_type(format.content_type()))
            .await
        {
            return Err(format!("send DlData 2 error: {}", e));
        }
        for _ in 0..WAIT_COUNT {
            if handler.recv_dldata.lock().unwrap().len() < recv_dldata_count {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            } else if queue_handler.recv_data_resp.lock().unwrap().len() < recv_dldata_resp_count {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        if handler.recv_dldata.lock().unwrap().len() < recv_dldata_count {
            return Err(format!("receive {} dldata", {
                handler.recv_dldata.lock().unwrap().len()
            }));
        } else if queue_handler.recv_data_resp.lock().unwrap().len() < recv_dldata_resp_count {
            return Err(format!("receive {} dldata-resp", {
                queue_handler.recv_data_resp.lock().unwrap().len()
            }));
        }

        let mut recv_1_count = recv_dldata_count - 1;
        let mut recv_2_count = 1;
        for _ in 0..recv_dldata_count {
            let recv_data = match { handler.recv_dldata.lock().unwrap().pop() } {
                None => return Err("receive no data".to_string()),
                Some(data) => data,
            };
            let correlation_id = recv_data.correlation_id.as_str();
            if correlation_id == "1" {
                if recv_1_count == 0 {
                    return Err("receive data-1 more than expect".to_string());
                }
                recv_1_count -= 1;
                expect(recv_data.as_ref()).equals(&send_data1)?;
            } else if correlation_id == "2" {
                if recv_2_count == 0 {
                    return Err("receive data-2 more than expect".to_string());
                }
                recv_2_count -= 1;
                expect(recv_data.as_ref()).equals(&send_data2)?;
            } else {
                return Err(format!("receive wrong data correlation {}", correlation_id));
            }
        }

        let mut recv_1_count = 1;
        let mut recv_2_count = 1;
        for _ in 0..recv_dldata_resp_count {
            let resp = match { queue_handler.recv_data_resp.lock().unwrap().pop() } {
                None => return Err("receive no response".to_string()),
                Some(resp) => resp,
            };
            let correlation_id = resp.correlation_id.as_str();
            if correlation_id == "1" {
                if recv_1_count == 0 {
                    return Err("receive resp-1 more than expect".to_string());
                }
                recv_1_count -= 1;
                expect(resp.data_id).equals(Some("1".to_string()))?;
                expect(resp.error).equals(None)?;
                expect(resp.message).equals(None)?;
            } else if correlation_id == "2" {
                if recv_2_count == 0 {
                    return Err("receive resp-2 more than expect".to_string());
                }
                recv_2_count -= 1;
                expect(resp.data_id).equals(None)?;
                expect(resp.error).equals(Some("2".to_string()))?;
                expect(resp.message).equals(Some("message 2".to_string()))?;
            } else {
                return Err(format!(
                    "receive wrong response correlation {}",
                    correlation_id
                ));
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

/// To test generating dldata-result in the specified format.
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
        id: "id_application".to_string(),
        name: "code_application".to_string(),
        prefetch: state.amqp_prefetch,
        shared_prefix: state.mqtt_shared_prefix.clone(),
        format: Format::Json,
        ..Default::default()
    };
    let mgr = ApplicationMgr::new(conn_pool.clone(), &host_uri, opts, handler.clone())?;
    mgr.set_format(format);
    expect(mgr.format()).equals(format)?;
    state.app_mgrs = Some(vec![mgr.clone()]);

    let queue_handler = Arc::new(TestDlDataResultHandler::new());
    let _queue_result = match conn {
        Connection::Amqp(conn, _) => {
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata-result".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
            }
            queue_result
        }
        Connection::Mqtt(conn, _) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(
                    "broker.application.unit_code.code_application.dldata-result".to_string(),
                )
                .is_recv(true)
                .reliable(true)
                .broadcast(false),
                &conn,
            );
            let mut queue_result = Queue::new(opts)?;
            queue_result.set_handler(queue_handler.clone());
            queue_result.set_msg_handler(queue_handler.clone());
            if let Err(e) = queue_result.connect() {
                return Err(format!("connect dldata-result queue error: {}", e));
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

        let result1 = DlDataResult {
            data_id: "1".to_string(),
            status: 0,
            message: None,
        };
        if let Err(e) = mgr.send_dldata_result(&result1).await {
            return Err(format!("send result1 error: {}", e));
        }
        let result2 = DlDataResult {
            data_id: "2".to_string(),
            status: 1,
            message: Some("message".to_string()),
        };
        if let Err(e) = mgr.send_dldata_result(&result2).await {
            return Err(format!("send result2 error: {}", e));
        }

        for _ in 0..WAIT_COUNT {
            if queue_handler.recv_data_result.lock().unwrap().len() < 2 {
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
                continue;
            }
        }
        if queue_handler.recv_data_result.lock().unwrap().len() < 2 {
            return Err(format!(
                "receive {}/2 result",
                queue_handler.recv_data_result.lock().unwrap().len()
            ));
        }

        for i in 0..2 {
            let result = match { queue_handler.recv_data_result.lock().unwrap().pop() } {
                None => return Err(format!("only receive {}/2 results", i)),
                Some(result) => result,
            };
            match result.data_id.as_str() {
                "1" => expect(result.as_ref()).equals(&result1)?,
                _ => expect(result.as_ref()).equals(&result2)?,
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

/// To encode downlink data in the specified format.
fn encode_dldata(data: &DlData, format: Format) -> Result<Vec<u8>, String> {
    match format {
        Format::Json => {
            let data = AppDlData {
                correlation_id: data.correlation_id.clone(),
                device_id: data.device_id.clone(),
                network_code: data.network_code.clone(),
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
