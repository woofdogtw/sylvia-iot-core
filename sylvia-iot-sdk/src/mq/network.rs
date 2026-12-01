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
use serde_json::{Map, Value};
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
    telemetry,
};

use crate::util::timestamp;

use super::{
    Connection, DataMqStatus, MgrStatus, Options, conn_key, get_connection,
    msg::{self, Message as _},
    new_data_queues, prefetch_value, remove_connection, serialize_hex,
};

/// Uplink data from network to broker.
pub struct UlData {
    pub time: Timestamp,
    pub network_addr: String,
    pub data: Vec<u8>,
    pub extension: Option<Map<String, Value>>,
}

/// Downlink data from broker to network.
pub struct DlData {
    pub data_id: String,
    pub publish: Timestamp,
    pub expires_in: i64,
    pub network_addr: String,
    pub data: Vec<u8>,
    pub extension: Option<Map<String, Value>>,
}

/// Downlink data result when processing or completing data transfer to the device.
#[derive(Clone, Serialize)]
pub struct DlDataResult {
    #[serde(rename = "dataId")]
    pub data_id: String,
    pub status: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Network control message from broker to network.
#[derive(Clone, Deserialize)]
#[serde(tag = "operation")]
pub enum NetworkCtrlMsg {
    #[serde(rename = "add-device")]
    AddDevice { time: Timestamp, new: CtrlAddDevice },
    #[serde(rename = "add-device-bulk")]
    AddDeviceBulk {
        time: Timestamp,
        new: CtrlAddDeviceBulk,
    },
    #[serde(rename = "add-device-range")]
    AddDeviceRange {
        time: Timestamp,
        new: CtrlAddDeviceRange,
    },
    #[serde(rename = "del-device")]
    DelDevice { time: Timestamp, new: CtrlDelDevice },
    #[serde(rename = "del-device-bulk")]
    DelDeviceBulk {
        time: Timestamp,
        new: CtrlDelDeviceBulk,
    },
    #[serde(rename = "del-device-range")]
    DelDeviceRange {
        time: Timestamp,
        new: CtrlDelDeviceRange,
    },
}

#[derive(Clone, Deserialize)]
pub struct CtrlAddDevice {
    #[serde(rename = "networkAddr")]
    pub network_addr: String,
}

#[derive(Clone, Deserialize)]
pub struct CtrlAddDeviceBulk {
    #[serde(rename = "networkAddrs")]
    pub network_addrs: Vec<String>,
}

#[derive(Clone, Deserialize)]
pub struct CtrlAddDeviceRange {
    #[serde(rename = "startAddr")]
    pub start_addr: String,
    #[serde(rename = "endAddr")]
    pub end_addr: String,
}

#[derive(Clone, Deserialize)]
pub struct CtrlDelDevice {
    #[serde(rename = "networkAddr")]
    pub network_addr: String,
}

#[derive(Clone, Deserialize)]
pub struct CtrlDelDeviceBulk {
    #[serde(rename = "networkAddrs")]
    pub network_addrs: Vec<String>,
}

#[derive(Clone, Deserialize)]
pub struct CtrlDelDeviceRange {
    #[serde(rename = "startAddr")]
    pub start_addr: String,
    #[serde(rename = "endAddr")]
    pub end_addr: String,
}

/// The manager for network queues.
#[derive(Clone)]
pub struct NetworkMgr {
    opts: Arc<Options>,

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
    /// Fired when a queue error occurs. Override to handle MQ-level errors.
    async fn on_error(&self, _mgr: &NetworkMgr, _err: Box<dyn StdError + Send + Sync>) {}

    /// Fired when one of the manager's queues encounters a state change.
    async fn on_status_change(&self, mgr: &NetworkMgr, status: MgrStatus);

    /// Fired when a [`DlData`] data is received.
    ///
    /// Return [`Err`] will NACK the data.
    /// The data may will be received again depending on the protocol (such as AMQP).
    async fn on_dldata(&self, mgr: &NetworkMgr, data: Box<DlData>) -> Result<(), ()>;

    /// Fired when a [`NetworkCtrlMsg`] data is received.
    ///
    /// Return [`Err`] will NACK the data.
    /// The data may will be received again depending on the protocol (such as AMQP).
    async fn on_ctrl(&self, mgr: &NetworkMgr, data: Box<NetworkCtrlMsg>) -> Result<(), ()>;
}

/// The event handler for [`general_mq::queue::GmqQueue`].
struct MgrMqEventHandler {
    mgr: NetworkMgr,
}

#[derive(Serialize)]
struct UlDataInner<'a> {
    #[serde(serialize_with = "timestamp::serialize")]
    time: Timestamp,
    #[serde(rename = "networkAddr")]
    network_addr: &'a str,
    #[serde(serialize_with = "serialize_hex")]
    data: &'a [u8],
    #[serde(skip_serializing_if = "Option::is_none")]
    extension: Option<&'a Map<String, Value>>,
}

/// Downlink data from broker to network. Intermediate strings are borrowed from the payload.
#[derive(Deserialize)]
struct DlDataInner<'a> {
    #[serde(rename = "dataId")]
    data_id: String,
    #[serde(borrow, rename = "pub")]
    publish: Cow<'a, str>,
    #[serde(rename = "expiresIn")]
    expires_in: i64,
    #[serde(rename = "networkAddr")]
    network_addr: String,
    #[serde(borrow)]
    data: Cow<'a, str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extension: Option<Map<String, Value>>,
}

const QUEUE_PREFIX: &'static str = "broker.network";
const ERR_PARAM_DEV: &'static str = "the `network_addr` must be a non-empty string";
const ERR_PARAM_DATA_ID: &'static str = "the `data_id` must be a non-empty string";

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

        let (uldata, dldata, _, dldata_result, ctrl) =
            new_data_queues(&conn, &opts, QUEUE_PREFIX, true)?;

        let mgr = NetworkMgr {
            opts: Arc::new(opts),
            conn_pool,
            conn_key: key,
            uldata,
            dldata,
            dldata_result,
            ctrl: ctrl.unwrap(),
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
        let mut q = { mgr.dldata_result.lock().unwrap().clone() };
        q.set_handler(mq_handler.clone());
        if let Err(e) = q.connect() {
            return Err(e.to_string());
        }
        let mut q = { mgr.ctrl.lock().unwrap().clone() };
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
    pub fn mq_status(&self) -> DataMqStatus {
        DataMqStatus {
            uldata: { self.uldata.lock().unwrap().status() },
            dldata: { self.dldata.lock().unwrap().status() },
            dldata_resp: QueueStatus::Closed,
            dldata_result: { self.dldata_result.lock().unwrap().status() },
            ctrl: { self.ctrl.lock().unwrap().status() },
        }
    }

    /// To close the manager queues.
    /// The underlying connection will be closed when there are no queues use it.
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

    /// Send uplink data to the broker.
    pub fn send_uldata(&self, data: &UlData) -> Result<(), Box<dyn StdError>> {
        if data.network_addr.len() == 0 {
            let err = IoError::new(ErrorKind::InvalidInput, ERR_PARAM_DEV.to_string());
            return Err(Box::new(err));
        }

        let payload = match self.opts.format {
            Format::Json => serde_json::to_vec(&UlDataInner {
                time: data.time,
                network_addr: data.network_addr.as_str(),
                data: data.data.as_slice(),
                extension: data.extension.as_ref(),
            })?,
            Format::Protobuf => msg::NetworkUlData {
                time: data.time.as_millisecond(),
                network_addr: data.network_addr.clone(),
                data: data.data.clone(),
                extension: data.extension.as_ref().map(msg_util::json_to_bytes),
            }
            .encode_to_vec(),
        };
        let queue = { (*self.uldata.lock().unwrap()).clone() };
        let props = MsgProps::new()
            .content_type(self.opts.format.content_type())
            .headers(telemetry::mq_headers());
        queue.check_msg_size(payload.len(), &props)?;
        task::spawn(async move {
            let _ = queue.send_msg(payload, props).await;
        });
        Ok(())
    }

    /// Send downlink result data to the broker.
    pub fn send_dldata_result(&self, data: &DlDataResult) -> Result<(), Box<dyn StdError>> {
        if data.data_id.len() == 0 {
            let err = IoError::new(ErrorKind::InvalidInput, ERR_PARAM_DATA_ID.to_string());
            return Err(Box::new(err));
        }

        let payload = match self.opts.format {
            Format::Json => serde_json::to_vec(&data)?,
            Format::Protobuf => msg::DlDataResult {
                data_id: data.data_id.clone(),
                status: data.status,
                message: data.message.clone(),
            }
            .encode_to_vec(),
        };
        let queue = { (*self.dldata_result.lock().unwrap()).clone() };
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
        const _FN_NAME: &'static str = "NetworkMgr.on_message";

        let queue_name = queue.name();
        let format = match Format::from_content_type(msg.content_type()) {
            None => {
                let _ = msg.ack().await;
                return;
            }
            Some(format) => format,
        };
        if queue_name.cmp(self.mgr.dldata.lock().unwrap().name()) == Ordering::Equal {
            let data = match format {
                Format::Protobuf => match decode_dldata(msg.payload()) {
                    Err(_) => {
                        let _ = msg.ack().await;
                        return;
                    }
                    Ok(data) => data,
                },
                Format::Json => match serde_json::from_slice::<DlDataInner>(msg.payload()) {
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
                        let publish = match data.publish.parse::<Timestamp>() {
                            Err(_) => {
                                let _ = msg.ack().await;
                                return;
                            }
                            Ok(publish) => publish,
                        };
                        DlData {
                            data_id: data.data_id,
                            publish,
                            expires_in: data.expires_in,
                            network_addr: data.network_addr,
                            data: data_bytes,
                            extension: data.extension,
                        }
                    }
                },
            };
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            let _ = match handler.on_dldata(&self.mgr, Box::new(data)).await {
                Err(_) => msg.nack().await,
                Ok(_) => msg.ack().await,
            };
        } else if queue_name.cmp(self.mgr.ctrl.lock().unwrap().name()) == Ordering::Equal {
            let data = match decode_ctrl(msg.payload(), format) {
                Err(_) => {
                    let _ = msg.ack().await;
                    return;
                }
                Ok(data) => data,
            };
            let handler = { self.mgr.handler.lock().unwrap().clone() };
            let _ = match handler.on_ctrl(&self.mgr, Box::new(data)).await {
                Err(_) => msg.nack().await,
                Ok(_) => msg.ack().await,
            };
        }
    }
}

fn decode_dldata(payload: &[u8]) -> Result<DlData, String> {
    let data = msg::NetworkDlData::decode(payload).map_err(|e| e.to_string())?;
    let extension = match data.extension.as_ref() {
        None => None,
        Some(ext) => Some(msg_util::bytes_to_json(ext)?),
    };
    Ok(DlData {
        data_id: data.data_id,
        publish: timestamp::from_millis(data.publish),
        expires_in: data.expires_in,
        network_addr: data.network_addr,
        data: data.data,
        extension,
    })
}

fn decode_ctrl(payload: &[u8], format: Format) -> Result<NetworkCtrlMsg, String> {
    if format == Format::Json {
        return serde_json::from_slice::<NetworkCtrlMsg>(payload).map_err(|e| e.to_string());
    }
    let ctrl = msg::NetworkCtrl::decode(payload).map_err(|e| e.to_string())?;
    let time = timestamp::from_millis(ctrl.time);
    match ctrl.operation {
        None => Err("no operation".to_string()),
        Some(msg::NetworkCtrlOp::AddDevice(v)) => Ok(NetworkCtrlMsg::AddDevice {
            time,
            new: CtrlAddDevice {
                network_addr: v.network_addr,
            },
        }),
        Some(msg::NetworkCtrlOp::AddDeviceBulk(v)) => Ok(NetworkCtrlMsg::AddDeviceBulk {
            time,
            new: CtrlAddDeviceBulk {
                network_addrs: v.network_addrs,
            },
        }),
        Some(msg::NetworkCtrlOp::AddDeviceRange(v)) => Ok(NetworkCtrlMsg::AddDeviceRange {
            time,
            new: CtrlAddDeviceRange {
                start_addr: v.start_addr,
                end_addr: v.end_addr,
            },
        }),
        Some(msg::NetworkCtrlOp::DelDevice(v)) => Ok(NetworkCtrlMsg::DelDevice {
            time,
            new: CtrlDelDevice {
                network_addr: v.network_addr,
            },
        }),
        Some(msg::NetworkCtrlOp::DelDeviceBulk(v)) => Ok(NetworkCtrlMsg::DelDeviceBulk {
            time,
            new: CtrlDelDeviceBulk {
                network_addrs: v.network_addrs,
            },
        }),
        Some(msg::NetworkCtrlOp::DelDeviceRange(v)) => Ok(NetworkCtrlMsg::DelDeviceRange {
            time,
            new: CtrlDelDeviceRange {
                start_addr: v.start_addr,
                end_addr: v.end_addr,
            },
        }),
    }
}
