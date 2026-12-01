use std::{
    cmp::Ordering,
    collections::HashMap,
    error::Error as StdError,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering as AtomicOrdering},
    },
    time::Duration,
};

use async_trait::async_trait;
use hex;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::{sync::watch, task, time};
use tracing::{Instrument, error, warn};
use url::Url;

use general_mq::{
    Error as GmqError, Queue,
    queue::{
        EventHandler as QueueEventHandler, GmqQueue, Message, MessageHandler, Status as QueueStatus,
    },
};
use sylvia_iot_corelib::{strings, telemetry};

pub use super::msg::{
    DlDataResult, NetworkCtrl, NetworkCtrlOp, NetworkDlData as DlData, NetworkUlData as UlData,
};

use super::{
    Connection, MAX_DATA_MSG_SIZE, MgrMqStatus, MgrStatus, Options, conn_key, data_size,
    get_connection,
    msg::{self, Format, Message as _},
    msg_props, new_ctrl_queues, new_data_queues, prefetch_value, remove_connection,
};

/// The manager for network queues.
#[derive(Clone)]
pub struct NetworkMgr {
    opts: Arc<Options>,
    format: Arc<AtomicU8>,

    // Information for delete connection automatically.
    conn_pool: Arc<Mutex<HashMap<String, Connection>>>,
    conn_key: String,

    uldata: Arc<Mutex<Queue>>,
    dldata: Arc<Mutex<Queue>>,
    dldata_result: Arc<Mutex<Queue>>,
    ctrl: Arc<Mutex<Queue>>,

    status: Arc<watch::Sender<MgrStatus>>,
    handler: Arc<Mutex<Arc<dyn EventHandler>>>,
}

/// Event handler trait for the [`NetworkMgr`].
#[async_trait]
pub trait EventHandler: Send + Sync {
    async fn on_status_change(&self, mgr: &NetworkMgr, status: MgrStatus);

    async fn on_uldata(&self, mgr: &NetworkMgr, data: Box<UlData>) -> Result<(), ()>;
    async fn on_dldata_result(&self, mgr: &NetworkMgr, data: Box<DlDataResult>) -> Result<(), ()>;
}

/// The event handler for [`general_mq::queue::GmqQueue`].
struct MgrMqEventHandler {
    mgr: NetworkMgr,
}

/// [`UlData`] in JSON.
#[derive(Deserialize)]
struct JsonUlData {
    time: String,
    #[serde(rename = "networkAddr")]
    network_addr: String,
    data: String,
    extension: Option<Map<String, Value>>,
}

/// [`DlData`] in JSON.
#[derive(Serialize)]
struct JsonDlData<'a> {
    #[serde(rename = "dataId")]
    data_id: &'a str,
    #[serde(rename = "pub")]
    publish: String,
    #[serde(rename = "expiresIn")]
    expires_in: i64,
    #[serde(rename = "networkAddr")]
    network_addr: &'a str,
    data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    extension: Option<Map<String, Value>>,
}

/// [`DlDataResult`] in JSON.
#[derive(Deserialize)]
struct JsonDlDataResult {
    #[serde(rename = "dataId")]
    data_id: String,
    status: i32,
    message: Option<String>,
}

const QUEUE_PREFIX: &'static str = "broker.network";

impl NetworkMgr {
    /// To create a manager instance.
    pub fn new(
        conn_pool: Arc<Mutex<HashMap<String, Connection>>>,
        host_uri: &Url,
        opts: Options,
        handler: Arc<dyn EventHandler>,
    ) -> Result<Self, String> {
        let conn = get_connection(&conn_pool, host_uri, opts.tls_config.clone(), opts.prefetch)?;
        let key = conn_key(host_uri, prefetch_value(opts.prefetch));

        let (uldata, dldata, _, dldata_result) = new_data_queues(&conn, &opts, QUEUE_PREFIX, true)?;
        let ctrl = new_ctrl_queues(&conn, &opts, QUEUE_PREFIX)?;

        let mgr = NetworkMgr {
            format: Arc::new(AtomicU8::new(opts.format.as_i32() as u8)),
            opts: Arc::new(opts),
            conn_pool,
            conn_key: key,
            uldata,
            dldata,
            dldata_result,
            ctrl,
            status: Arc::new(watch::channel(MgrStatus::NotReady).0),
            handler: Arc::new(Mutex::new(handler)),
        };
        let mq_handler = Arc::new(MgrMqEventHandler { mgr: mgr.clone() });
        let mut q = { mgr.uldata.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        q.set_msg_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.dldata.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.dldata_result.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        q.set_msg_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.ctrl.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        match conn {
            Connection::Amqp(_, counter) => {
                *counter.lock().unwrap() += 4;
            }
            Connection::Mqtt(_, counter) => {
                *counter.lock().unwrap() += 4;
            }
        }
        Ok(mgr)
    }

    /// The associated unit ID of the network.
    pub fn unit_id(&self) -> &str {
        self.opts.unit_id.as_str()
    }

    /// The associated unit code of the network.
    pub fn unit_code(&self) -> &str {
        self.opts.unit_code.as_str()
    }

    /// The network ID.
    pub fn id(&self) -> &str {
        self.opts.id.as_str()
    }

    /// The network code.
    pub fn name(&self) -> &str {
        self.opts.name.as_str()
    }

    /// The format of sent messages.
    pub fn format(&self) -> Format {
        Format::from_i32(self.format.load(AtomicOrdering::Relaxed) as i32)
    }

    /// To change the format of sent messages.
    pub fn set_format(&self, format: Format) {
        self.format
            .store(format.as_i32() as u8, AtomicOrdering::Relaxed);
    }

    /// Manager status.
    pub fn status(&self) -> MgrStatus {
        *self.status.borrow()
    }

    /// To get a receiver of the manager status.
    pub fn status_watch(&self) -> watch::Receiver<MgrStatus> {
        self.status.subscribe()
    }

    /// To wait for [`MgrStatus::Ready`] or the timeout.
    pub async fn wait_ready(
        &self,
        timeout: Duration,
    ) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let mut status = self.status_watch();
        match time::timeout(timeout, status.wait_for(|s| *s == MgrStatus::Ready)).await {
            Ok(Ok(_)) => Ok(()),
            _ => Err(Box::new(GmqError::ConnectTimeout)),
        }
    }

    /// Detail status of each message queue. Please ignore `dldata_resp`.
    pub fn mq_status(&self) -> MgrMqStatus {
        MgrMqStatus {
            uldata: { self.uldata.lock().unwrap().status() },
            dldata: { self.dldata.lock().unwrap().status() },
            dldata_resp: QueueStatus::Closed,
            dldata_result: { self.dldata_result.lock().unwrap().status() },
            ctrl: { self.ctrl.lock().unwrap().status() },
        }
    }

    /// To close the manager queues.
    pub async fn close(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let mut q = { self.uldata.lock().unwrap().clone() };
        q.close().await?;
        let mut q = { self.dldata.lock().unwrap().clone() };
        q.close().await?;
        let mut q = { self.dldata_result.lock().unwrap().clone() };
        q.close().await?;
        let mut q = { self.ctrl.lock().unwrap().clone() };
        q.close().await?;

        remove_connection(&self.conn_pool, &self.conn_key, 4).await
    }

    /// Send downlink data to the network.
    pub fn send_dldata(&self, data: &DlData) -> Result<(), Box<dyn StdError>> {
        let format = self.format();
        let payload = match format {
            Format::Json => serde_json::to_vec(&JsonDlData {
                data_id: data.data_id.as_str(),
                publish: msg::ms_to_time(data.publish),
                expires_in: data.expires_in,
                network_addr: data.network_addr.as_str(),
                data: hex::encode(data.data.as_slice()),
                extension: data
                    .extension
                    .as_ref()
                    .and_then(|ext| msg::bytes_to_json(ext).ok()),
            })?,
            Format::Protobuf => data.encode_to_vec(),
        };
        let queue = { (*self.dldata.lock().unwrap()).clone() };
        let props = msg_props(format);
        queue.check_msg_size(payload.len(), &props)?;
        task::spawn(async move {
            let _ = queue.send_msg(payload, props).await;
        });
        Ok(())
    }

    /// Send control data to the network.
    pub async fn send_ctrl(
        &self,
        ctrl: &NetworkCtrl,
    ) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let format = self.format();
        let payload = match format {
            Format::Json => {
                let (operation, new) = match ctrl.operation.as_ref() {
                    None => return Err("no operation".into()),
                    Some(NetworkCtrlOp::AddDevice(v)) => {
                        ("add-device", json!({"networkAddr": v.network_addr}))
                    }
                    Some(NetworkCtrlOp::AddDeviceBulk(v)) => {
                        ("add-device-bulk", json!({"networkAddrs": v.network_addrs}))
                    }
                    Some(NetworkCtrlOp::AddDeviceRange(v)) => (
                        "add-device-range",
                        json!({"startAddr": v.start_addr, "endAddr": v.end_addr}),
                    ),
                    Some(NetworkCtrlOp::DelDevice(v)) => {
                        ("del-device", json!({"networkAddr": v.network_addr}))
                    }
                    Some(NetworkCtrlOp::DelDeviceBulk(v)) => {
                        ("del-device-bulk", json!({"networkAddrs": v.network_addrs}))
                    }
                    Some(NetworkCtrlOp::DelDeviceRange(v)) => (
                        "del-device-range",
                        json!({"startAddr": v.start_addr, "endAddr": v.end_addr}),
                    ),
                };
                let ctrl = json!({
                    "time": msg::ms_to_time(ctrl.time),
                    "operation": operation,
                    "new": new,
                });
                serde_json::to_vec(&ctrl)?
            }
            Format::Protobuf => ctrl.encode_to_vec(),
        };
        let queue = { (*self.ctrl.lock().unwrap()).clone() };
        queue.send_msg(payload, msg_props(format)).await
    }
}

#[async_trait]
impl QueueEventHandler for MgrMqEventHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, _status: QueueStatus) {
        let uldata_status = { self.mgr.uldata.lock().unwrap().status() };
        let dldata_status = { self.mgr.dldata.lock().unwrap().status() };
        let dldata_result_status = { self.mgr.dldata_result.lock().unwrap().status() };
        let ctrl_status = { self.mgr.ctrl.lock().unwrap().status() };

        let status = match uldata_status == QueueStatus::Connected
            && dldata_status == QueueStatus::Connected
            && dldata_result_status == QueueStatus::Connected
            && ctrl_status == QueueStatus::Connected
        {
            false => MgrStatus::NotReady,
            true => MgrStatus::Ready,
        };

        let changed = self
            .mgr
            .status
            .send_if_modified(|current| match *current == status {
                false => {
                    *current = status;
                    true
                }
                true => false,
            });
        if changed {
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            handler.on_status_change(&self.mgr, status).await;
        }
    }
}

#[async_trait]
impl MessageHandler for MgrMqEventHandler {
    // Validate and decode data.
    async fn on_message(&self, queue: Arc<dyn GmqQueue>, msg: Box<dyn Message>) {
        let span = telemetry::mq_span(queue.name(), &msg.headers());
        self.handle_message(queue, msg).instrument(span).await
    }
}

impl MgrMqEventHandler {
    /// To handle the message in the span of the message.
    async fn handle_message(&self, queue: Arc<dyn GmqQueue>, msg: Box<dyn Message>) {
        const FN_NAME: &'static str = "NetworkMgr.on_message";

        let queue_name = queue.name();
        let format = match Format::from_content_type(msg.content_type()) {
            None => {
                warn!(
                    "[{}] unknown content type {:?} from {}",
                    FN_NAME,
                    msg.content_type(),
                    queue_name
                );
                if let Err(e) = msg.ack().await {
                    error!("[{}] ACK message error: {}", FN_NAME, e);
                }
                return;
            }
            Some(format) => format,
        };
        if queue_name.cmp(self.mgr.uldata.lock().unwrap().name()) == Ordering::Equal {
            let data = match decode_uldata(msg.payload(), format) {
                Err(e) => {
                    warn!("[{}] invalid data from {}: {}", FN_NAME, queue_name, e);
                    if let Err(e) = msg.ack().await {
                        error!("[{}] ACK message error: {}", FN_NAME, e);
                    }
                    return;
                }
                Ok(data) => data,
            };
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            match handler.on_uldata(&self.mgr, Box::new(data)).await {
                Err(_) => {
                    if let Err(e) = msg.nack().await {
                        error!("[{}] NACK message error: {}", FN_NAME, e);
                    }
                }
                Ok(_) => {
                    if let Err(e) = msg.ack().await {
                        error!("[{}] ACK message error: {}", FN_NAME, e);
                    }
                }
            }
        } else if queue_name.cmp(self.mgr.dldata_result.lock().unwrap().name()) == Ordering::Equal {
            let data = match decode_dldata_result(msg.payload(), format) {
                Err(e) => {
                    warn!("[{}] invalid data from {}: {}", FN_NAME, queue_name, e);
                    if let Err(e) = msg.ack().await {
                        error!("[{}] ACK message error: {}", FN_NAME, e);
                    }
                    return;
                }
                Ok(data) => data,
            };
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            match handler.on_dldata_result(&self.mgr, Box::new(data)).await {
                Err(_) => {
                    if let Err(e) = msg.nack().await {
                        error!("[{}] NACK message error: {}", FN_NAME, e);
                    }
                }
                Ok(_) => {
                    if let Err(e) = msg.ack().await {
                        error!("[{}] ACK message error: {}", FN_NAME, e);
                    }
                }
            }
        }
    }
}

/// To decode and normalize uplink data.
fn decode_uldata(payload: &[u8], format: Format) -> Result<UlData, String> {
    let mut data = match format {
        Format::Json => {
            if strings::json_has_nul(payload) {
                return Err("NUL character".to_string());
            }
            let data = serde_json::from_slice::<JsonUlData>(payload).map_err(|e| e.to_string())?;
            let time = match data.time.parse::<Timestamp>() {
                Err(e) => return Err(format!("invalid time: {}", e)),
                Ok(time) => time,
            };
            let bytes = match hex::decode(data.data.as_str()) {
                Err(e) => return Err(format!("invalid data: {}", e)),
                Ok(bytes) => bytes,
            };
            UlData {
                time: time.as_millisecond(),
                network_addr: data.network_addr,
                data: bytes,
                extension: data.extension.as_ref().map(msg::json_to_bytes),
            }
        }
        Format::Protobuf => {
            let data = UlData::decode(payload).map_err(|e| e.to_string())?;
            if data.network_addr.contains('\0')
                || data
                    .extension
                    .as_ref()
                    .is_some_and(|ext| strings::json_has_nul(ext))
            {
                return Err("NUL character".to_string());
            }
            if let Some(ext) = data.extension.as_ref() {
                msg::bytes_to_json(ext).map_err(|e| format!("invalid extension: {}", e))?;
            }
            data
        }
    };
    if data.network_addr.len() == 0 {
        return Err("empty network address".to_string());
    }
    data.network_addr = data.network_addr.to_lowercase();
    // The broker adds fields when forwarding the data, so limit the size of the data.
    let size = data_size(data.encoded_len(), data.data.len());
    if size > MAX_DATA_MSG_SIZE {
        return Err(format!("data too large ({} bytes)", size));
    }
    Ok(data)
}

/// To decode the downlink data result.
fn decode_dldata_result(payload: &[u8], format: Format) -> Result<DlDataResult, String> {
    let data = match format {
        Format::Json => {
            if strings::json_has_nul(payload) {
                return Err("NUL character".to_string());
            }
            let data =
                serde_json::from_slice::<JsonDlDataResult>(payload).map_err(|e| e.to_string())?;
            DlDataResult {
                data_id: data.data_id,
                status: data.status,
                message: data.message,
            }
        }
        Format::Protobuf => {
            let data = DlDataResult::decode(payload).map_err(|e| e.to_string())?;
            if data.data_id.contains('\0')
                || data.message.as_ref().is_some_and(|m| m.contains('\0'))
            {
                return Err("NUL character".to_string());
            }
            data
        }
    };
    if data.data_id.len() == 0 {
        return Err("empty data ID".to_string());
    }
    if data.message.as_ref().is_some_and(|m| m.len() == 0) {
        return Err("empty message".to_string());
    }
    Ok(data)
}
