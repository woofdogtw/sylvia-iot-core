use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::HashMap,
    error::Error as StdError,
    io::{Error as IoError, ErrorKind},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use hex;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{self, Map, Value};
use tokio::{sync::watch, task, time};
use tracing::Instrument;
use url::Url;

use general_mq::{
    Error as GmqError, MsgProps, Queue,
    queue::{
        EventHandler as QueueEventHandler, GmqQueue, Message, MessageHandler, Status as QueueStatus,
    },
};

use sylvia_iot_corelib::{
    msg::{self as msg_util, Format},
    telemetry, timestamp,
};

use super::{
    Connection, DataMqStatus, MgrStatus, Options, conn_key, get_connection,
    msg::{self, Message as _},
    new_data_queues, prefetch_value, remove_connection, serialize_hex,
};

/// Uplink data from broker to application.
pub struct UlData {
    pub data_id: String,
    pub time: Timestamp,
    pub publish: Timestamp,
    pub device_id: String,
    pub network_id: String,
    pub network_code: String,
    pub network_addr: String,
    pub is_public: bool,
    pub data: Vec<u8>,
    pub extension: Option<Map<String, Value>>,
}

/// Downlink data from application to broker.
pub struct DlData {
    pub correlation_id: String,
    pub device_id: Option<String>,
    pub network_code: Option<String>,
    pub network_addr: Option<String>,
    pub data: Vec<u8>,
    pub extension: Option<Map<String, Value>>,
}

/// Downlink data response for [`DlData`].
#[derive(Deserialize)]
pub struct DlDataResp {
    #[serde(rename = "correlationId")]
    pub correlation_id: String,
    #[serde(rename = "dataId")]
    pub data_id: Option<String>,
    pub error: Option<String>,
    pub message: Option<String>,
}

/// Downlink data result when processing or completing data transfer to the device.
#[derive(Deserialize)]
pub struct DlDataResult {
    #[serde(rename = "dataId")]
    pub data_id: String,
    pub status: i32,
    pub message: Option<String>,
}

/// The manager for application queues.
#[derive(Clone)]
pub struct ApplicationMgr {
    opts: Arc<Options>,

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
    /// Fired when a queue error occurs. Override to handle MQ-level errors.
    async fn on_error(&self, _mgr: &ApplicationMgr, _err: Box<dyn StdError + Send + Sync>) {}

    /// Fired when one of the manager's queues encounters a state change.
    async fn on_status_change(&self, mgr: &ApplicationMgr, status: MgrStatus);

    /// Fired when a [`UlData`] data is received.
    ///
    /// Return [`Err`] will NACK the data.
    /// The data may will be received again depending on the protocol (such as AMQP).
    async fn on_uldata(&self, mgr: &ApplicationMgr, data: Box<UlData>) -> Result<(), ()>;

    /// Fired when a [`DlDataResp`] data is received.
    ///
    /// Return [`Err`] will NACK the data.
    /// The data may will be received again depending on the protocol (such as AMQP).
    async fn on_dldata_resp(&self, mgr: &ApplicationMgr, data: Box<DlDataResp>) -> Result<(), ()>;

    /// Fired when a [`DlDataResult`] data is received.
    ///
    /// Return [`Err`] will NACK the data.
    /// The data may will be received again depending on the protocol (such as AMQP).
    async fn on_dldata_result(
        &self,
        mgr: &ApplicationMgr,
        data: Box<DlDataResult>,
    ) -> Result<(), ()>;
}

/// The event handler for [`general_mq::queue::GmqQueue`].
struct MgrMqEventHandler {
    mgr: ApplicationMgr,
}

/// Uplink data from broker to application. Intermediate strings are borrowed from the payload.
#[derive(Deserialize)]
struct UlDataInner<'a> {
    #[serde(rename = "dataId")]
    data_id: String,
    #[serde(borrow)]
    time: Cow<'a, str>,
    #[serde(borrow, rename = "pub")]
    publish: Cow<'a, str>,
    #[serde(rename = "deviceId")]
    device_id: String,
    #[serde(rename = "networkId")]
    network_id: String,
    #[serde(rename = "networkCode")]
    network_code: String,
    #[serde(rename = "networkAddr")]
    network_addr: String,
    #[serde(rename = "isPublic")]
    is_public: bool,
    #[serde(borrow)]
    data: Cow<'a, str>,
    extension: Option<Map<String, Value>>,
}

#[derive(Clone, Serialize)]
struct DlDataInner<'a> {
    #[serde(rename = "correlationId")]
    correlation_id: &'a str,
    #[serde(rename = "deviceId", skip_serializing_if = "Option::is_none")]
    device_id: Option<&'a str>,
    #[serde(rename = "networkCode", skip_serializing_if = "Option::is_none")]
    network_code: Option<&'a str>,
    #[serde(rename = "networkAddr", skip_serializing_if = "Option::is_none")]
    network_addr: Option<&'a str>,
    #[serde(serialize_with = "serialize_hex")]
    data: &'a [u8],
    #[serde(skip_serializing_if = "Option::is_none")]
    extension: Option<&'a Map<String, Value>>,
}

const QUEUE_PREFIX: &'static str = "broker.application";
const ERR_PARAM_CORR_ID: &'static str = "the `correlation_id` must be a non-empty string";
const ERR_PARAM_DEV: &'static str = "one of `device_id` or [`network_code`, `network_addr`] pair must be provided with non-empty string";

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

        let (uldata, dldata, dldata_resp, dldata_result, _) =
            new_data_queues(&conn, &opts, QUEUE_PREFIX, false)?;

        let mgr = ApplicationMgr {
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
        q.set_msg_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.dldata.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.dldata_resp.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        q.set_msg_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.dldata_result.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        q.set_msg_handler(mq_handler.clone());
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

    /// Detail status of each message queue. Please ignore `ctrl`.
    pub fn mq_status(&self) -> DataMqStatus {
        DataMqStatus {
            uldata: { self.uldata.lock().unwrap().status() },
            dldata: { self.dldata.lock().unwrap().status() },
            dldata_resp: { self.dldata_resp.lock().unwrap().status() },
            dldata_result: { self.dldata_result.lock().unwrap().status() },
            ctrl: QueueStatus::Closed,
        }
    }

    /// To close the manager queues.
    /// The underlying connection will be closed when there are no queues use it.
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

    /// Send downlink data [`DlData`] to the broker.
    pub fn send_dldata(&self, data: &DlData) -> Result<(), Box<dyn StdError>> {
        if data.correlation_id.len() == 0 {
            let err = IoError::new(ErrorKind::InvalidInput, ERR_PARAM_CORR_ID.to_string());
            return Err(Box::new(err));
        }
        if data.device_id.is_none() {
            if data.network_code.is_none() || data.network_addr.is_none() {
                let err = IoError::new(ErrorKind::InvalidInput, ERR_PARAM_DEV.to_string());
                return Err(Box::new(err));
            } else if data.network_code.as_ref().unwrap().len() == 0
                || data.network_addr.as_ref().unwrap().len() == 0
            {
                let err = IoError::new(ErrorKind::InvalidInput, ERR_PARAM_DEV.to_string());
                return Err(Box::new(err));
            }
        } else if data.device_id.as_ref().unwrap().len() == 0 {
            let err = IoError::new(ErrorKind::InvalidInput, ERR_PARAM_DEV.to_string());
            return Err(Box::new(err));
        }

        let payload = match self.opts.format {
            Format::Json => serde_json::to_vec(&DlDataInner {
                correlation_id: data.correlation_id.as_str(),
                device_id: data.device_id.as_deref(),
                network_code: data.network_code.as_deref(),
                network_addr: data.network_addr.as_deref(),
                data: data.data.as_slice(),
                extension: data.extension.as_ref(),
            })?,
            Format::Protobuf => msg::ApplicationDlData {
                correlation_id: data.correlation_id.clone(),
                device_id: data.device_id.clone(),
                network_code: data.network_code.clone(),
                network_addr: data.network_addr.clone(),
                data: data.data.clone(),
                extension: data.extension.as_ref().map(msg_util::json_to_bytes),
            }
            .encode_to_vec(),
        };
        let queue = { (*self.dldata.lock().unwrap()).clone() };
        let props = MsgProps::new()
            .content_type(self.opts.format.content_type())
            .headers(telemetry::mq_headers());
        queue.check_msg_size(payload.len(), &props)?;
        task::spawn(async move {
            let _ = queue.send_msg(payload, props).await;
        });
        Ok(())
    }
}

#[async_trait]
impl QueueEventHandler for MgrMqEventHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, err: Box<dyn StdError + Send + Sync>) {
        let handler = { self.mgr.handler.lock().unwrap().clone() };
        handler.on_error(&self.mgr, err).await;
    }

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
        const _FN_NAME: &'static str = "ApplicationMgr.on_message";

        let queue_name = queue.name();
        let format = match Format::from_content_type(msg.content_type()) {
            None => {
                let _ = msg.ack().await;
                return;
            }
            Some(format) => format,
        };
        if queue_name.cmp(self.mgr.uldata.lock().unwrap().name()) == Ordering::Equal {
            let data = match format {
                Format::Protobuf => match decode_uldata(msg.payload()) {
                    Err(_) => {
                        let _ = msg.ack().await;
                        return;
                    }
                    Ok(data) => data,
                },
                Format::Json => match serde_json::from_slice::<UlDataInner>(msg.payload()) {
                    Err(_) => {
                        let _ = msg.ack().await;
                        return;
                    }
                    Ok(data) => {
                        let data_bytes = match data.data.len() {
                            0 => vec![],
                            _ => match hex::decode(data.data.as_ref()) {
                                Err(_) => {
                                    let _ = msg.ack().await;
                                    return;
                                }
                                Ok(data) => data,
                            },
                        };
                        let time = match data.time.parse::<Timestamp>() {
                            Err(_) => {
                                let _ = msg.ack().await;
                                return;
                            }
                            Ok(time) => time,
                        };
                        let publish = match data.publish.parse::<Timestamp>() {
                            Err(_) => {
                                let _ = msg.ack().await;
                                return;
                            }
                            Ok(publish) => publish,
                        };
                        UlData {
                            data_id: data.data_id,
                            time,
                            publish,
                            device_id: data.device_id,
                            network_id: data.network_id,
                            network_code: data.network_code,
                            network_addr: data.network_addr,
                            is_public: data.is_public,
                            data: data_bytes,
                            extension: data.extension,
                        }
                    }
                },
            };
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            let _ = match handler.on_uldata(&self.mgr, Box::new(data)).await {
                Err(_) => msg.nack().await,
                Ok(_) => msg.ack().await,
            };
        } else if queue_name.cmp(self.mgr.dldata_resp.lock().unwrap().name()) == Ordering::Equal {
            let data = match decode_dldata_resp(msg.payload(), format) {
                Err(_) => {
                    let _ = msg.ack().await;
                    return;
                }
                Ok(data) => data,
            };
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            let _ = match handler.on_dldata_resp(&self.mgr, Box::new(data)).await {
                Err(_) => msg.nack().await,
                Ok(_) => msg.ack().await,
            };
        } else if queue_name.cmp(self.mgr.dldata_result.lock().unwrap().name()) == Ordering::Equal {
            let data = match decode_dldata_result(msg.payload(), format) {
                Err(_) => {
                    let _ = msg.ack().await;
                    return;
                }
                Ok(data) => data,
            };
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            let _ = match handler.on_dldata_result(&self.mgr, Box::new(data)).await {
                Err(_) => msg.nack().await,
                Ok(_) => msg.ack().await,
            };
        }
    }
}

fn decode_uldata(payload: &[u8]) -> Result<UlData, String> {
    let data = msg::ApplicationUlData::decode(payload).map_err(|e| e.to_string())?;
    let extension = match data.extension.as_ref() {
        None => None,
        Some(ext) => Some(msg_util::bytes_to_json(ext)?),
    };
    Ok(UlData {
        data_id: data.data_id,
        time: timestamp::from_millis(data.time),
        publish: timestamp::from_millis(data.publish),
        device_id: data.device_id,
        network_id: data.network_id,
        network_code: data.network_code,
        network_addr: data.network_addr,
        is_public: data.is_public,
        data: data.data,
        extension,
    })
}

fn decode_dldata_resp(payload: &[u8], format: Format) -> Result<DlDataResp, String> {
    match format {
        Format::Json => serde_json::from_slice::<DlDataResp>(payload).map_err(|e| e.to_string()),
        Format::Protobuf => {
            let data = msg::ApplicationDlDataResp::decode(payload).map_err(|e| e.to_string())?;
            Ok(DlDataResp {
                correlation_id: data.correlation_id,
                data_id: data.data_id,
                error: data.error,
                message: data.message,
            })
        }
    }
}

fn decode_dldata_result(payload: &[u8], format: Format) -> Result<DlDataResult, String> {
    match format {
        Format::Json => serde_json::from_slice::<DlDataResult>(payload).map_err(|e| e.to_string()),
        Format::Protobuf => {
            let data = msg::DlDataResult::decode(payload).map_err(|e| e.to_string())?;
            Ok(DlDataResult {
                data_id: data.data_id,
                status: data.status,
                message: data.message,
            })
        }
    }
}
