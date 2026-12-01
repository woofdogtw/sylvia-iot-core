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
use sylvia_iot_corelib::{strings, telemetry, timestamp};
use sylvia_iot_coremgr::libs::mq::msg::{self, Format, Message as _};

use super::{super::config::DataData as DataMqConfig, Connection, new_data_queue};
use crate::models::{Model, coremgr_opdata::CoremgrOpData};

#[derive(Clone)]
struct DataHandler {
    model: Arc<dyn Model>,
}

#[derive(Deserialize)]
#[serde(tag = "kind")]
enum RecvDataMsg {
    #[serde(rename = "operation")]
    Operation { data: CmOpData },
}

#[derive(Deserialize)]
struct CmOpData {
    #[serde(rename = "dataId")]
    data_id: String,
    #[serde(rename = "reqTime")]
    req_time: String,
    #[serde(rename = "resTime")]
    res_time: String,
    #[serde(rename = "latencyMs")]
    latency_ms: i64,
    status: i32,
    #[serde(rename = "sourceIp")]
    source_ip: String,
    method: String,
    path: String,
    body: Option<Map<String, Value>>,
    #[serde(rename = "userId")]
    user_id: String,
    #[serde(rename = "clientId")]
    client_id: String,
    #[serde(rename = "errCode")]
    err_code: Option<String>,
    #[serde(rename = "errMessage")]
    err_message: Option<String>,
}

const QUEUE_NAME: &'static str = "coremgr.data";

/// Create a receive queue to receive data from `coremgr.data` queue.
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
        let result = self
            .model
            .coremgr_opdata()
            .add(&data_msg)
            .await
            .map_err(|e| e.to_string());
        if let Err(e) = result {
            error!(
                "[{}] {} add coremgr_opdata error: {}",
                FN_NAME, queue_name, e
            );
            time::sleep(Duration::from_secs(1)).await;
            if let Err(e) = msg.nack().await {
                error!("[{}] {} NACK error: {}", FN_NAME, queue_name, e);
            }
            return;
        }
        if let Err(e) = msg.ack().await {
            error!("[{}] {} ACK error: {}", FN_NAME, queue_name, e);
        }
    }
}

/// To decode the message in Protobuf or JSON (no content type). Messages with NUL characters are
/// invalid.
fn decode(msg: &dyn Message) -> Result<CoremgrOpData, String> {
    let payload = msg.payload();
    match Format::from_content_type(msg.content_type()) {
        None => Err(format!("unknown content type {:?}", msg.content_type())),
        Some(Format::Json) => {
            if strings::json_has_nul(payload) {
                return Err("NUL character".to_string());
            }
            let RecvDataMsg::Operation { data } =
                serde_json::from_slice::<RecvDataMsg>(payload).map_err(|e| e.to_string())?;
            let time = |name: &str, time: &str| match time.parse::<Timestamp>() {
                Err(e) => Err(format!("parse {} \"{}\" error: {}", name, time, e)),
                Ok(time) => Ok(time),
            };
            Ok(CoremgrOpData {
                req_time: time("req_time", data.req_time.as_str())?,
                res_time: time("res_time", data.res_time.as_str())?,
                data_id: data.data_id,
                latency_ms: data.latency_ms,
                status: data.status,
                source_ip: data.source_ip,
                method: data.method,
                path: data.path,
                body: data.body,
                user_id: data.user_id,
                client_id: data.client_id,
                err_code: data.err_code,
                err_message: data.err_message,
            })
        }
        Some(Format::Protobuf) => {
            let data = match msg::DataMsg::decode(payload) {
                Err(e) => return Err(e.to_string()),
                Ok(data) => match data.kind {
                    Some(msg::DataKind::Operation(data)) => data,
                    None => return Err("no kind".to_string()),
                },
            };
            let has_nul = [
                Some(&data.data_id),
                Some(&data.source_ip),
                Some(&data.method),
                Some(&data.path),
                Some(&data.user_id),
                Some(&data.client_id),
                data.err_code.as_ref(),
                data.err_message.as_ref(),
            ]
            .iter()
            .flatten()
            .any(|v| v.contains('\0'))
                || data
                    .body
                    .as_ref()
                    .is_some_and(|body| strings::json_has_nul(body));
            if has_nul {
                return Err("NUL character".to_string());
            }
            let body = match data.body.as_ref() {
                None => None,
                Some(body) => Some(msg::bytes_to_json(body)?),
            };
            Ok(CoremgrOpData {
                data_id: data.data_id,
                req_time: timestamp::from_millis(data.req_time),
                res_time: timestamp::from_millis(data.res_time),
                latency_ms: data.latency_ms,
                status: data.status,
                source_ip: data.source_ip,
                method: data.method,
                path: data.path,
                body,
                user_id: data.user_id,
                client_id: data.client_id,
                err_code: data.err_code,
                err_message: data.err_message,
            })
        }
    }
}
