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
use serde::{Deserialize, Serialize};
use serde_json::{self, Map, Value};
use tokio::{sync::watch, task, time};
use tracing::{Instrument, error, warn};
use url::Url;

use general_mq::{
    Error as GmqError, Queue,
    queue::{
        EventHandler as QueueEventHandler, GmqQueue, Message, MessageHandler, Status as QueueStatus,
    },
};
use sylvia_iot_corelib::{err, strings, telemetry};

pub use super::msg::{
    ApplicationDlData as DlData, ApplicationDlDataResp as DlDataResp, ApplicationUlData as UlData,
    DlDataResult,
};

use super::{
    Connection, MAX_DATA_MSG_SIZE, MgrMqStatus, MgrStatus, Options, conn_key, data_size,
    get_connection,
    msg::{self, Format, Message as _},
    msg_props, new_data_queues, prefetch_value, remove_connection,
};

/// The manager for application queues.
#[derive(Clone)]
pub struct ApplicationMgr {
    opts: Arc<Options>,
    format: Arc<AtomicU8>,

    // Information for delete connection automatically.
    conn_pool: Arc<Mutex<HashMap<String, Connection>>>,
    conn_key: String,

    uldata: Arc<Mutex<Queue>>,
    dldata: Arc<Mutex<Queue>>,
    dldata_resp: Arc<Mutex<Queue>>,
    dldata_result: Arc<Mutex<Queue>>,

    status: Arc<watch::Sender<MgrStatus>>,
    handler: Arc<Mutex<Arc<dyn EventHandler>>>,
}

/// Event handler trait for the [`ApplicationMgr`].
#[async_trait]
pub trait EventHandler: Send + Sync {
    async fn on_status_change(&self, mgr: &ApplicationMgr, status: MgrStatus);

    async fn on_dldata(
        &self,
        mgr: &ApplicationMgr,
        data: Box<DlData>,
    ) -> Result<Box<DlDataResp>, ()>;
}

/// The event handler for [`general_mq::queue::GmqQueue`].
struct MgrMqEventHandler {
    mgr: ApplicationMgr,
}

/// [`UlData`] in JSON.
#[derive(Serialize)]
struct JsonUlData<'a> {
    #[serde(rename = "dataId")]
    data_id: &'a str,
    time: String,
    #[serde(rename = "pub")]
    publish: String,
    #[serde(rename = "deviceId")]
    device_id: &'a str,
    #[serde(rename = "networkId")]
    network_id: &'a str,
    #[serde(rename = "networkCode")]
    network_code: &'a str,
    #[serde(rename = "networkAddr")]
    network_addr: &'a str,
    #[serde(rename = "isPublic")]
    is_public: bool,
    profile: &'a str,
    data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    extension: Option<Map<String, Value>>,
}

/// [`DlData`] in JSON.
#[derive(Deserialize)]
struct JsonDlData {
    #[serde(rename = "correlationId")]
    correlation_id: String,
    #[serde(rename = "deviceId")]
    device_id: Option<String>,
    #[serde(rename = "networkCode")]
    network_code: Option<String>,
    #[serde(rename = "networkAddr")]
    network_addr: Option<String>,
    data: String,
    extension: Option<Map<String, Value>>,
}

/// [`DlDataResp`] in JSON.
#[derive(Serialize)]
struct JsonDlDataResp<'a> {
    #[serde(rename = "correlationId")]
    correlation_id: &'a str,
    #[serde(rename = "dataId", skip_serializing_if = "Option::is_none")]
    data_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'a str>,
}

/// [`DlDataResult`] in JSON.
#[derive(Serialize)]
struct JsonDlDataResult<'a> {
    #[serde(rename = "dataId")]
    data_id: &'a str,
    status: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'a str>,
}

const QUEUE_PREFIX: &'static str = "broker.application";

impl ApplicationMgr {
    /// To create a manager instance.
    pub fn new(
        conn_pool: Arc<Mutex<HashMap<String, Connection>>>,
        host_uri: &Url,
        opts: Options,
        handler: Arc<dyn EventHandler>,
    ) -> Result<Self, String> {
        if opts.unit_id.len() == 0 {
            return Err("`unit_id` cannot be empty for application".to_string());
        }

        let conn = get_connection(&conn_pool, host_uri, opts.tls_config.clone(), opts.prefetch)?;

        let key = conn_key(host_uri, prefetch_value(opts.prefetch));

        let (uldata, dldata, dldata_resp, dldata_result) =
            new_data_queues(&conn, &opts, QUEUE_PREFIX, false)?;

        let mgr = ApplicationMgr {
            format: Arc::new(AtomicU8::new(opts.format.as_i32() as u8)),
            opts: Arc::new(opts),
            conn_pool,
            conn_key: key,
            uldata,
            dldata,
            dldata_resp: dldata_resp.unwrap(),
            dldata_result,
            status: Arc::new(watch::channel(MgrStatus::NotReady).0),
            handler: Arc::new(Mutex::new(handler)),
        };
        let mq_handler = Arc::new(MgrMqEventHandler { mgr: mgr.clone() });
        let mut q = { mgr.uldata.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.dldata.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        q.set_msg_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.dldata_resp.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.dldata_result.lock().unwrap().clone() };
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

    /// The associated unit ID of the application.
    pub fn unit_id(&self) -> &str {
        self.opts.unit_id.as_str()
    }

    /// The associated unit code of the application.
    pub fn unit_code(&self) -> &str {
        self.opts.unit_code.as_str()
    }

    /// The application ID.
    pub fn id(&self) -> &str {
        self.opts.id.as_str()
    }

    /// The application code.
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

    /// Detail status of each message queue.
    pub fn mq_status(&self) -> MgrMqStatus {
        MgrMqStatus {
            uldata: { self.uldata.lock().unwrap().status() },
            dldata: { self.dldata.lock().unwrap().status() },
            dldata_resp: { self.dldata_resp.lock().unwrap().status() },
            dldata_result: { self.dldata_result.lock().unwrap().status() },
            ctrl: QueueStatus::Closed,
        }
    }

    /// To close the manager queues.
    pub async fn close(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let mut q = { self.uldata.lock().unwrap().clone() };
        q.close().await?;
        let mut q = { self.dldata.lock().unwrap().clone() };
        q.close().await?;
        let mut q = { self.dldata_resp.lock().unwrap().clone() };
        q.close().await?;
        let mut q = { self.dldata_result.lock().unwrap().clone() };
        q.close().await?;

        remove_connection(&self.conn_pool, &self.conn_key, 4).await
    }

    /// Send uplink data to the application.
    pub fn send_uldata(&self, data: &UlData) -> Result<(), Box<dyn StdError>> {
        let format = self.format();
        let payload = match format {
            Format::Json => serde_json::to_vec(&JsonUlData {
                data_id: data.data_id.as_str(),
                time: msg::ms_to_time(data.time),
                publish: msg::ms_to_time(data.publish),
                device_id: data.device_id.as_str(),
                network_id: data.network_id.as_str(),
                network_code: data.network_code.as_str(),
                network_addr: data.network_addr.as_str(),
                is_public: data.is_public,
                profile: data.profile.as_str(),
                data: hex::encode(data.data.as_slice()),
                extension: json_extension(data.extension.as_deref()),
            })?,
            Format::Protobuf => data.encode_to_vec(),
        };
        let queue = { (*self.uldata.lock().unwrap()).clone() };
        let props = msg_props(format);
        queue.check_msg_size(payload.len(), &props)?;
        task::spawn(async move {
            let _ = queue.send_msg(payload, props).await;
        });
        Ok(())
    }

    /// Send downlink response for a downlink data to the application in the format of the downlink
    /// data.
    pub async fn send_dldata_resp(
        &self,
        data: &DlDataResp,
        format: Format,
    ) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let payload = match format {
            Format::Json => serde_json::to_vec(&JsonDlDataResp {
                correlation_id: data.correlation_id.as_str(),
                data_id: data.data_id.as_deref(),
                error: data.error.as_deref(),
                message: data.message.as_deref(),
            })?,
            Format::Protobuf => data.encode_to_vec(),
        };
        let queue = { (*self.dldata_resp.lock().unwrap()).clone() };
        queue.send_msg(payload, msg_props(format)).await
    }

    /// Send the downlink data process result to the application.
    pub async fn send_dldata_result(
        &self,
        data: &DlDataResult,
    ) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let format = self.format();
        let payload = match format {
            Format::Json => serde_json::to_vec(&JsonDlDataResult {
                data_id: data.data_id.as_str(),
                status: data.status,
                message: data.message.as_deref(),
            })?,
            Format::Protobuf => data.encode_to_vec(),
        };
        let queue = { (*self.dldata_result.lock().unwrap()).clone() };
        queue.send_msg(payload, msg_props(format)).await
    }
}

#[async_trait]
impl QueueEventHandler for MgrMqEventHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, _status: QueueStatus) {
        let status = match { self.mgr.uldata.lock().unwrap().status() } == QueueStatus::Connected
            && { self.mgr.dldata.lock().unwrap().status() } == QueueStatus::Connected
            && { self.mgr.dldata_resp.lock().unwrap().status() } == QueueStatus::Connected
            && { self.mgr.dldata_result.lock().unwrap().status() } == QueueStatus::Connected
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
        const FN_NAME: &'static str = "ApplicationMgr.on_message";

        let queue_name = queue.name();
        if queue_name.cmp(self.mgr.dldata.lock().unwrap().name()) == Ordering::Equal {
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
            let data = match parse_dldata_msg(msg.payload(), format) {
                Err(resp) => {
                    warn!("[{}] invalid format from {}", FN_NAME, queue_name);
                    if let Err(e) = msg.ack().await {
                        error!("[{}] ACK message error: {}", FN_NAME, e);
                    }
                    if let Err(e) = self.mgr.send_dldata_resp(&resp, format).await {
                        error!("[{}] send response error: {}", FN_NAME, e);
                    }
                    return;
                }
                Ok(data) => data,
            };
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            match handler.on_dldata(&self.mgr, Box::new(data)).await {
                Err(_) => {
                    if let Err(e) = msg.nack().await {
                        error!("[{}] NACK message error: {}", FN_NAME, e);
                    }
                }
                Ok(resp) => {
                    if let Err(e) = msg.ack().await {
                        error!("[{}] ACK message error: {}", FN_NAME, e);
                    }
                    if let Err(e) = self.mgr.send_dldata_resp(resp.as_ref(), format).await {
                        error!("[{}] send response error: {}", FN_NAME, e);
                    }
                }
            }
        }
    }
}

/// Parses downlink data from the application and responds error for wrong format data.
fn parse_dldata_msg(msg: &[u8], format: Format) -> Result<DlData, DlDataResp> {
    let error = |correlation_id: &str, message: &str| DlDataResp {
        correlation_id: correlation_id.to_string(),
        error: Some(err::E_PARAM.to_string()),
        message: Some(message.to_string()),
        ..Default::default()
    };
    let mut data = match format {
        Format::Json => {
            let data = match serde_json::from_slice::<JsonDlData>(msg) {
                Err(_) => return Err(error("", "invalid format")),
                Ok(data) => data,
            };
            if strings::json_has_nul(msg) {
                return Err(error(
                    data.correlation_id.as_str(),
                    "NUL character is not allowed",
                ));
            }
            let bytes = match hex::decode(data.data.as_str()) {
                Err(_) => return Err(error(data.correlation_id.as_str(), "invalid `data`")),
                Ok(bytes) => bytes,
            };
            DlData {
                correlation_id: data.correlation_id,
                device_id: data.device_id,
                network_code: data.network_code,
                network_addr: data.network_addr,
                data: bytes,
                extension: data.extension.as_ref().map(msg::json_to_bytes),
            }
        }
        Format::Protobuf => {
            let data = match DlData::decode(msg) {
                Err(_) => return Err(error("", "invalid format")),
                Ok(data) => data,
            };
            let has_nul = [
                Some(&data.correlation_id),
                data.device_id.as_ref(),
                data.network_code.as_ref(),
                data.network_addr.as_ref(),
            ]
            .iter()
            .flatten()
            .any(|s| s.contains('\0'))
                || data
                    .extension
                    .as_ref()
                    .is_some_and(|ext| strings::json_has_nul(ext));
            if has_nul {
                return Err(error(
                    data.correlation_id.as_str(),
                    "NUL character is not allowed",
                ));
            }
            if let Some(ext) = data.extension.as_ref() {
                if msg::bytes_to_json(ext).is_err() {
                    return Err(error(data.correlation_id.as_str(), "invalid `extension`"));
                }
            }
            data
        }
    };

    let correlation_id = data.correlation_id.clone();
    if correlation_id.len() == 0 {
        return Err(error("", "invalid `correlationId`"));
    }
    match data.device_id.as_ref() {
        None => {
            match data.network_code.as_ref() {
                None => return Err(error(correlation_id.as_str(), "missing `networkCode`")),
                Some(code) => {
                    let code = code.to_lowercase();
                    if !strings::is_code(code.as_str()) {
                        return Err(error(correlation_id.as_str(), "invalid `networkCode`"));
                    }
                    data.network_code = Some(code);
                }
            }
            match data.network_addr.as_ref() {
                None => return Err(error(correlation_id.as_str(), "missing `networkAddr`")),
                Some(addr) => match addr.len() {
                    0 => return Err(error(correlation_id.as_str(), "invalid `networkAddr`")),
                    _ => data.network_addr = Some(addr.to_lowercase()),
                },
            }
        }
        Some(device_id) => {
            if device_id.len() == 0 {
                return Err(error(correlation_id.as_str(), "invalid `deviceId`"));
            }
        }
    }
    // The broker adds fields when forwarding the data, so limit the size of the data.
    if data_size(data.encoded_len(), data.data.len()) > MAX_DATA_MSG_SIZE {
        return Err(error(correlation_id.as_str(), "data too large"));
    }
    Ok(data)
}

/// To convert the extension in JSON bytes to a JSON object for JSON messages.
fn json_extension(extension: Option<&[u8]>) -> Option<Map<String, Value>> {
    extension.and_then(|ext| msg::bytes_to_json(ext).ok())
}
