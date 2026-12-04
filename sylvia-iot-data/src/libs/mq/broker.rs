use std::{
    collections::HashMap,
    error::Error as StdError,
    io::{Error as IoError, ErrorKind},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use jiff::Timestamp;
use rustls::ClientConfig;
use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::time;
use tracing::{Instrument, error, info, warn};

use general_mq::{
    Queue,
    queue::{EventHandler, GmqQueue, Message, MessageHandler, Status},
};
use sylvia_iot_broker::libs::mq::msg::{self, Format, Message as _};
use sylvia_iot_corelib::{strings, telemetry, timestamp};

use super::{super::config::DataData as DataMqConfig, Connection, new_data_queue};
use crate::models::{
    Model,
    application_dldata::{
        ApplicationDlData, UpdateQueryCond as ApplicationDlDataCond,
        Updates as ApplicationDlDataUpdate,
    },
    application_uldata::ApplicationUlData,
    network_dldata::{
        NetworkDlData, UpdateQueryCond as NetworkDlDataCond, Updates as NetworkDlDataUpdate,
    },
    network_uldata::NetworkUlData,
};

#[derive(Clone)]
struct DataHandler {
    model: Arc<dyn Model>,
}

#[derive(Deserialize)]
#[serde(tag = "kind")]
enum RecvDataMsg {
    #[serde(rename = "application-uldata")]
    AppUlData { data: AppUlData },
    #[serde(rename = "application-dldata")]
    AppDlData { data: AppDlData },
    #[serde(rename = "application-dldata-result")]
    AppDlDataResult { data: AppDlDataResult },
    #[serde(rename = "network-uldata")]
    NetUlData { data: NetUlData },
    #[serde(rename = "network-dldata")]
    NetDlData { data: NetDlData },
    #[serde(rename = "network-dldata-result")]
    NetDlDataResult { data: NetDlDataResult },
}

#[derive(Deserialize)]
struct AppUlData {
    #[serde(rename = "dataId")]
    data_id: String,
    proc: String,
    #[serde(rename = "pub")]
    publish: String,
    #[serde(rename = "unitCode")]
    unit_code: Option<String>,
    #[serde(rename = "networkCode")]
    network_code: String,
    #[serde(rename = "networkAddr")]
    network_addr: String,
    #[serde(rename = "unitId")]
    unit_id: String,
    #[serde(rename = "deviceId")]
    device_id: String,
    time: String,
    profile: String,
    data: String,
    extension: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
struct AppDlData {
    #[serde(rename = "dataId")]
    data_id: String,
    proc: String,
    status: i32,
    #[serde(rename = "unitId")]
    unit_id: String,
    #[serde(rename = "deviceId")]
    device_id: Option<String>,
    #[serde(rename = "networkCode")]
    network_code: Option<String>,
    #[serde(rename = "networkAddr")]
    network_addr: Option<String>,
    profile: String,
    data: String,
    extension: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
struct AppDlDataResult {
    #[serde(rename = "dataId")]
    data_id: String,
    resp: String,
    status: i32,
}

#[derive(Deserialize)]
struct NetUlData {
    #[serde(rename = "dataId")]
    data_id: String,
    proc: String,
    #[serde(rename = "unitCode")]
    unit_code: Option<String>,
    #[serde(rename = "networkCode")]
    network_code: String,
    #[serde(rename = "networkAddr")]
    network_addr: String,
    #[serde(rename = "unitId")]
    unit_id: Option<String>,
    #[serde(rename = "deviceId")]
    device_id: Option<String>,
    time: String,
    profile: String,
    data: String,
    extension: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
struct NetDlData {
    #[serde(rename = "dataId")]
    data_id: String,
    proc: String,
    #[serde(rename = "pub")]
    publish: String,
    status: i32,
    #[serde(rename = "unitId")]
    unit_id: String,
    #[serde(rename = "deviceId")]
    device_id: String,
    #[serde(rename = "networkCode")]
    network_code: String,
    #[serde(rename = "networkAddr")]
    network_addr: String,
    profile: String,
    data: String,
    extension: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
struct NetDlDataResult {
    #[serde(rename = "dataId")]
    data_id: String,
    resp: String,
    status: i32,
}

const QUEUE_NAME: &'static str = "broker.data";

/// Create a receive queue to receive data from `broker.data` queue.
pub fn new(
    model: Arc<dyn Model>,
    mq_conns: &mut HashMap<String, Connection>,
    tls_config: Option<Arc<ClientConfig>>,
    config: &DataMqConfig,
) -> Result<Queue, Box<dyn StdError>> {
    let handler = Arc::new(DataHandler { model });
    match new_data_queue(
        mq_conns,
        tls_config,
        config,
        QUEUE_NAME,
        handler.clone(),
        handler,
    ) {
        Err(e) => Err(Box::new(IoError::new(ErrorKind::Other, e))),
        Ok(q) => Ok(q),
    }
}

#[async_trait]
impl EventHandler for DataHandler {
    async fn on_error(&self, queue: Arc<dyn GmqQueue>, err: Box<dyn StdError + Send + Sync>) {
        const FN_NAME: &'static str = "DataHandler::on_error";
        let queue_name = queue.name();
        error!("[{}] {} error: {}", FN_NAME, queue_name, err);
    }

    async fn on_status(&self, queue: Arc<dyn GmqQueue>, status: Status) {
        const FN_NAME: &'static str = "DataHandler::on_status";
        let queue_name = queue.name();

        match status {
            Status::Connected => info!("[{}] {} connected", queue_name, FN_NAME),
            _ => warn!("[{}] {} status to {:?}", FN_NAME, queue_name, status),
        }
    }
}

#[async_trait]
impl MessageHandler for DataHandler {
    async fn on_message(&self, queue: Arc<dyn GmqQueue>, msg: Box<dyn Message>) {
        let span = telemetry::mq_span(queue.name(), &msg.headers());
        self.handle_message(queue, msg).instrument(span).await
    }
}

impl DataHandler {
    /// To handle the message in the span of the message.
    async fn handle_message(&self, queue: Arc<dyn GmqQueue>, msg: Box<dyn Message>) {
        const FN_NAME: &'static str = "DataHandler::on_message";
        let queue_name = queue.name();

        let data_msg = match decode(msg.as_ref()) {
            Err(e) => {
                warn!("[{}] {} decode error: {}", FN_NAME, queue_name, e);
                if let Err(e) = msg.ack().await {
                    error!("[{}] {} ACK error: {}", FN_NAME, queue_name, e);
                }
                return;
            }
            Ok(msg) => msg,
        };
        let result = match data_msg {
            msg::DataKind::ApplicationUlData(data) => match to_app_uldata(data) {
                Err(e) => Err(e),
                Ok(data) => Ok(self
                    .model
                    .application_uldata()
                    .add(&data)
                    .await
                    .map_err(|e| e.to_string())),
            },
            msg::DataKind::ApplicationDlData(data) => match to_app_dldata(data) {
                Err(e) => Err(e),
                Ok(data) => Ok(self
                    .model
                    .application_dldata()
                    .add(&data)
                    .await
                    .map_err(|e| e.to_string())),
            },
            msg::DataKind::ApplicationDlDataResult(data) => {
                let cond = ApplicationDlDataCond {
                    data_id: data.data_id.as_str(),
                };
                let updates = ApplicationDlDataUpdate {
                    resp: timestamp::from_millis(data.resp),
                    status: data.status,
                };
                Ok(self
                    .model
                    .application_dldata()
                    .update(&cond, &updates)
                    .await
                    .map_err(|e| e.to_string()))
            }
            msg::DataKind::NetworkUlData(data) => match to_net_uldata(data) {
                Err(e) => Err(e),
                Ok(data) => Ok(self
                    .model
                    .network_uldata()
                    .add(&data)
                    .await
                    .map_err(|e| e.to_string())),
            },
            msg::DataKind::NetworkDlData(data) => match to_net_dldata(data) {
                Err(e) => Err(e),
                Ok(data) => Ok(self
                    .model
                    .network_dldata()
                    .add(&data)
                    .await
                    .map_err(|e| e.to_string())),
            },
            msg::DataKind::NetworkDlDataResult(data) => {
                let cond = NetworkDlDataCond {
                    data_id: data.data_id.as_str(),
                };
                let updates = NetworkDlDataUpdate {
                    resp: timestamp::from_millis(data.resp),
                    status: data.status,
                };
                Ok(self
                    .model
                    .network_dldata()
                    .update(&cond, &updates)
                    .await
                    .map_err(|e| e.to_string()))
            }
        };
        match result {
            Err(e) => warn!("[{}] {} invalid data: {}", FN_NAME, queue_name, e),
            Ok(Err(e)) => {
                error!("[{}] {} write data error: {}", FN_NAME, queue_name, e);
                time::sleep(Duration::from_secs(1)).await;
                if let Err(e) = msg.nack().await {
                    error!("[{}] {} NACK error: {}", FN_NAME, queue_name, e);
                }
                return;
            }
            Ok(Ok(_)) => (),
        }
        if let Err(e) = msg.ack().await {
            error!("[{}] {} ACK error: {}", FN_NAME, queue_name, e);
        }
    }
}

/// To decode the message in Protobuf or JSON (no content type). Messages with NUL characters are
/// invalid.
fn decode(msg: &dyn Message) -> Result<msg::DataKind, String> {
    let payload = msg.payload();
    match Format::from_content_type(msg.content_type()) {
        None => Err(format!("unknown content type {:?}", msg.content_type())),
        Some(Format::Json) => {
            if strings::json_has_nul(payload) {
                return Err("NUL character".to_string());
            }
            match serde_json::from_slice::<RecvDataMsg>(payload) {
                Err(e) => Err(e.to_string()),
                Ok(data) => json_to_msg(data),
            }
        }
        Some(Format::Protobuf) => match msg::DataMsg::decode(payload) {
            Err(e) => Err(e.to_string()),
            Ok(data) => match data.kind {
                None => Err("no kind".to_string()),
                Some(kind) => {
                    check_nul(&kind)?;
                    Ok(kind)
                }
            },
        },
    }
}

/// To check NUL characters of Protobuf messages.
fn check_nul(kind: &msg::DataKind) -> Result<(), String> {
    let (strs, extension): (Vec<Option<&String>>, Option<&Vec<u8>>) = match kind {
        msg::DataKind::ApplicationUlData(d) => (
            vec![
                Some(&d.data_id),
                d.unit_code.as_ref(),
                Some(&d.network_code),
                Some(&d.network_addr),
                Some(&d.unit_id),
                Some(&d.device_id),
                Some(&d.profile),
            ],
            d.extension.as_ref(),
        ),
        msg::DataKind::ApplicationDlData(d) => (
            vec![
                Some(&d.data_id),
                Some(&d.unit_id),
                d.device_id.as_ref(),
                d.network_code.as_ref(),
                d.network_addr.as_ref(),
                Some(&d.profile),
            ],
            d.extension.as_ref(),
        ),
        msg::DataKind::NetworkUlData(d) => (
            vec![
                Some(&d.data_id),
                d.unit_code.as_ref(),
                Some(&d.network_code),
                Some(&d.network_addr),
                d.unit_id.as_ref(),
                d.device_id.as_ref(),
                Some(&d.profile),
            ],
            d.extension.as_ref(),
        ),
        msg::DataKind::NetworkDlData(d) => (
            vec![
                Some(&d.data_id),
                Some(&d.unit_id),
                Some(&d.device_id),
                Some(&d.network_code),
                Some(&d.network_addr),
                Some(&d.profile),
            ],
            d.extension.as_ref(),
        ),
        msg::DataKind::ApplicationDlDataResult(d) | msg::DataKind::NetworkDlDataResult(d) => {
            (vec![Some(&d.data_id)], None)
        }
    };
    if strs.iter().flatten().any(|v| v.contains('\0'))
        || extension.is_some_and(|ext| strings::json_has_nul(ext))
    {
        return Err("NUL character".to_string());
    }
    Ok(())
}

/// To convert the JSON message of older brokers.
fn json_to_msg(data: RecvDataMsg) -> Result<msg::DataKind, String> {
    let ms = |name: &str, time: &str| match time.parse::<Timestamp>() {
        Err(e) => Err(format!("parse {} \"{}\" error: {}", name, time, e)),
        Ok(time) => Ok(time.as_millisecond()),
    };
    let bytes = |data: &str| hex::decode(data).map_err(|e| format!("invalid data: {}", e));
    let ext = |ext: Option<Map<String, Value>>| ext.as_ref().map(msg::json_to_bytes);
    Ok(match data {
        RecvDataMsg::AppUlData { data: d } => {
            msg::DataKind::ApplicationUlData(msg::DataApplicationUlData {
                proc: ms("proc", d.proc.as_str())?,
                publish: ms("pub", d.publish.as_str())?,
                time: ms("time", d.time.as_str())?,
                data: bytes(d.data.as_str())?,
                extension: ext(d.extension),
                data_id: d.data_id,
                unit_code: d.unit_code,
                network_code: d.network_code,
                network_addr: d.network_addr,
                unit_id: d.unit_id,
                device_id: d.device_id,
                profile: d.profile,
            })
        }
        RecvDataMsg::AppDlData { data: d } => {
            msg::DataKind::ApplicationDlData(msg::DataApplicationDlData {
                proc: ms("proc", d.proc.as_str())?,
                data: bytes(d.data.as_str())?,
                extension: ext(d.extension),
                data_id: d.data_id,
                status: d.status,
                unit_id: d.unit_id,
                device_id: d.device_id,
                network_code: d.network_code,
                network_addr: d.network_addr,
                profile: d.profile,
            })
        }
        RecvDataMsg::AppDlDataResult { data: d } => {
            msg::DataKind::ApplicationDlDataResult(msg::DataDlDataResult {
                resp: ms("resp", d.resp.as_str())?,
                data_id: d.data_id,
                status: d.status,
            })
        }
        RecvDataMsg::NetUlData { data: d } => {
            msg::DataKind::NetworkUlData(msg::DataNetworkUlData {
                proc: ms("proc", d.proc.as_str())?,
                time: ms("time", d.time.as_str())?,
                data: bytes(d.data.as_str())?,
                extension: ext(d.extension),
                data_id: d.data_id,
                unit_code: d.unit_code,
                network_code: d.network_code,
                network_addr: d.network_addr,
                unit_id: d.unit_id,
                device_id: d.device_id,
                profile: d.profile,
            })
        }
        RecvDataMsg::NetDlData { data: d } => {
            msg::DataKind::NetworkDlData(msg::DataNetworkDlData {
                proc: ms("proc", d.proc.as_str())?,
                publish: ms("pub", d.publish.as_str())?,
                data: bytes(d.data.as_str())?,
                extension: ext(d.extension),
                data_id: d.data_id,
                status: d.status,
                unit_id: d.unit_id,
                device_id: d.device_id,
                network_code: d.network_code,
                network_addr: d.network_addr,
                profile: d.profile,
            })
        }
        RecvDataMsg::NetDlDataResult { data: d } => {
            msg::DataKind::NetworkDlDataResult(msg::DataDlDataResult {
                resp: ms("resp", d.resp.as_str())?,
                data_id: d.data_id,
                status: d.status,
            })
        }
    })
}

/// To convert the extension in JSON bytes.
fn to_extension(extension: Option<Vec<u8>>) -> Result<Option<Map<String, Value>>, String> {
    match extension {
        None => Ok(None),
        Some(ext) => msg::bytes_to_json(ext.as_slice()).map(Some),
    }
}

fn to_app_uldata(d: msg::DataApplicationUlData) -> Result<ApplicationUlData, String> {
    Ok(ApplicationUlData {
        data_id: d.data_id,
        proc: timestamp::from_millis(d.proc),
        publish: timestamp::from_millis(d.publish),
        unit_code: d.unit_code,
        network_code: d.network_code,
        network_addr: d.network_addr,
        unit_id: d.unit_id,
        device_id: d.device_id,
        time: timestamp::from_millis(d.time),
        profile: d.profile,
        data: hex::encode(d.data),
        extension: to_extension(d.extension)?,
    })
}

fn to_app_dldata(d: msg::DataApplicationDlData) -> Result<ApplicationDlData, String> {
    Ok(ApplicationDlData {
        data_id: d.data_id,
        proc: timestamp::from_millis(d.proc),
        resp: None,
        status: d.status,
        unit_id: d.unit_id,
        device_id: d.device_id,
        network_code: d.network_code,
        network_addr: d.network_addr,
        profile: d.profile,
        data: hex::encode(d.data),
        extension: to_extension(d.extension)?,
    })
}

fn to_net_uldata(d: msg::DataNetworkUlData) -> Result<NetworkUlData, String> {
    Ok(NetworkUlData {
        data_id: d.data_id,
        proc: timestamp::from_millis(d.proc),
        unit_code: d.unit_code,
        network_code: d.network_code,
        network_addr: d.network_addr,
        unit_id: d.unit_id,
        device_id: d.device_id,
        time: timestamp::from_millis(d.time),
        profile: d.profile,
        data: hex::encode(d.data),
        extension: to_extension(d.extension)?,
    })
}

fn to_net_dldata(d: msg::DataNetworkDlData) -> Result<NetworkDlData, String> {
    Ok(NetworkDlData {
        data_id: d.data_id,
        proc: timestamp::from_millis(d.proc),
        publish: timestamp::from_millis(d.publish),
        resp: None,
        status: d.status,
        unit_id: d.unit_id,
        device_id: d.device_id,
        network_code: d.network_code,
        network_addr: d.network_addr,
        profile: d.profile,
        data: hex::encode(d.data),
        extension: to_extension(d.extension)?,
    })
}
