//! To management queues for applications and networks.
//!
//! For applications, the [`application::ApplicationMgr`] manages the following kind of queues:
//! - uldata: uplink data from the broker to the application.
//! - dldata: downlink data from the application to the broker.
//! - dldata-resp: the response of downlink data.
//! - dldata-result: the data process result from the network.
//!
//! For networks, the [`network::NetworkMgr`] manages the following kind of queues:
//! - uldata: device uplink data from the network to the broker.
//! - dldata: downlink data from the broker to the network.
//! - dldata-result: the data process result from the network.

use std::{
    collections::HashMap,
    error::Error as StdError,
    sync::{Arc, Mutex},
};

use rustls::ClientConfig;
use serde::{Deserialize, Serialize};
use url::Url;

use general_mq::{
    AmqpConnection, AmqpConnectionOptions, AmqpQueueOptions, MqttConnection, MqttConnectionOptions,
    MqttQueueOptions, MsgProps, Queue, QueueOptions, connection::GmqConnection, queue::Status,
};
use sylvia_iot_corelib::{msg::Format, telemetry};

pub mod application;
pub mod control;
pub mod data;
pub mod msg;
pub mod network;

/// The general connection type with reference counter for upper layer maintenance.
#[derive(Clone)]
pub enum Connection {
    Amqp(AmqpConnection, Arc<Mutex<isize>>),
    Mqtt(MqttConnection, Arc<Mutex<isize>>),
}

/// Manager status.
#[derive(Clone, Copy, PartialEq)]
pub enum MgrStatus {
    /// One or more queues are not connected.
    NotReady,
    /// All queues are connected.
    Ready,
}

/// Detail queue connection status.
pub struct MgrMqStatus {
    /// For `uldata`.
    pub uldata: Status,
    /// For `dldata`.
    pub dldata: Status,
    /// For `dldata-resp`.
    pub dldata_resp: Status,
    /// For `dldata-result`.
    pub dldata_result: Status,
    /// For `ctrl`.
    pub ctrl: Status,
}

/// The options of the application/network manager.
#[derive(Default, Deserialize, Serialize)]
pub struct Options {
    /// The associated unit ID of the application/network. Empty for public network.
    #[serde(rename = "unitId")]
    pub unit_id: String,
    /// The associated unit code of the application/network. Empty for public network.
    #[serde(rename = "unitCode")]
    pub unit_code: String,
    /// The associated application/network ID.
    pub id: String,
    /// The associated application/network code.
    pub name: String,
    /// AMQP prefetch option and MQTT receive maximum option.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefetch: Option<u16>,
    pub persistent: bool,
    /// MQTT shared queue prefix option.
    #[serde(rename = "sharedPrefix", skip_serializing_if = "Option::is_none")]
    pub shared_prefix: Option<String>,
    /// The initial format of sent messages.
    #[serde(default)]
    pub format: Format,
    /// TLS configuration of the connection.
    #[serde(skip)]
    pub tls_config: Option<Arc<ClientConfig>>,
}

/// Support application/network host schemes.
pub const SUPPORT_SCHEMES: &'static [&'static str] = &["amqp", "amqps", "mqtt", "mqtts"];

/// The maximum size of the uplink/downlink data message (normalized and serialized) from
/// networks/applications. This reserves 16 KiB of the default MQTT maximum packet size (1 MiB) for
/// the fields that the broker adds when forwarding the data to applications, networks and the data
/// channel.
pub const MAX_DATA_MSG_SIZE: usize = 1024 * 1024 - 16 * 1024;

/// The default prefetch value for AMQP and the receive maximum for MQTT.
const DEF_PREFETCH: u16 = 100;
/// The estimated size of JSON field names and quotes of data messages.
const DATA_MSG_FIELDS_SIZE: usize = 512;

impl Options {
    /// To convert to the Protobuf control message.
    pub fn to_msg(&self) -> msg::CtrlMgrOptions {
        msg::CtrlMgrOptions {
            unit_id: self.unit_id.clone(),
            unit_code: self.unit_code.clone(),
            id: self.id.clone(),
            name: self.name.clone(),
            prefetch: self.prefetch.map(|v| v as u32),
            persistent: self.persistent,
            shared_prefix: self.shared_prefix.clone(),
            format: self.format.as_i32(),
        }
    }

    /// To convert from the Protobuf control message.
    pub fn from_msg(opts: msg::CtrlMgrOptions) -> Self {
        Options {
            format: Format::from_i32(opts.format),
            unit_id: opts.unit_id,
            unit_code: opts.unit_code,
            id: opts.id,
            name: opts.name,
            prefetch: opts.prefetch.map(|v| v.min(u16::MAX as u32) as u16),
            persistent: opts.persistent,
            shared_prefix: opts.shared_prefix,
            tls_config: None,
        }
    }
}

/// To create the message properties with the content type of the format and the trace context of
/// the current span.
pub fn msg_props(format: Format) -> MsgProps {
    MsgProps::new()
        .content_type(format.content_type())
        .headers(telemetry::mq_headers())
}

/// To estimate the size of the data message in JSON. The data in JSON is a hexadecimal string, and
/// the field names of JSON are within the reserved space.
fn data_size(encoded_len: usize, data_len: usize) -> usize {
    encoded_len + data_len + DATA_MSG_FIELDS_SIZE
}

/// Utility function to get the message queue connection instance. A new connection will be created
/// if the key (see [`conn_key`]) does not exist.
fn get_connection(
    conn_pool: &Arc<Mutex<HashMap<String, Connection>>>,
    host_uri: &Url,
    tls_config: Option<Arc<ClientConfig>>,
    prefetch: Option<u16>,
) -> Result<Connection, String> {
    let prefetch = prefetch_value(prefetch);
    let key = conn_key(host_uri, prefetch);
    let mut mutex = conn_pool.lock().unwrap();
    if let Some(conn) = mutex.get(&key) {
        return Ok(conn.clone());
    }

    match host_uri.scheme() {
        "amqp" | "amqps" => {
            let opts = AmqpConnectionOptions::new(host_uri.to_string()).tls_config(tls_config);
            let mut conn = AmqpConnection::new(opts)?;
            let _ = conn.connect();
            let conn = Connection::Amqp(conn, Arc::new(Mutex::new(0)));
            mutex.insert(key, conn.clone());
            Ok(conn)
        }
        "mqtt" | "mqtts" => {
            let opts = MqttConnectionOptions::new(host_uri.to_string())
                .tls_config(tls_config)
                .receive_maximum(prefetch);
            let mut conn = MqttConnection::new(opts)?;
            let _ = conn.connect();
            let conn = Connection::Mqtt(conn, Arc::new(Mutex::new(0)));
            mutex.insert(key, conn.clone());
            Ok(conn)
        }
        s => Err(format!("unsupport scheme {}", s)),
    }
}

/// Utility function to remove connection from the pool if the reference count meet zero.
async fn remove_connection(
    conn_pool: &Arc<Mutex<HashMap<String, Connection>>>,
    key: &String,
    count: isize,
) -> Result<(), Box<dyn StdError + Send + Sync>> {
    let conn = {
        let mut mutex = conn_pool.lock().unwrap();
        match mutex.get(key) {
            None => return Ok(()),
            Some(conn) => match conn {
                Connection::Amqp(_, counter) => {
                    let mut mutex = counter.lock().unwrap();
                    *mutex -= count;
                    if *mutex > 0 {
                        return Ok(());
                    }
                }
                Connection::Mqtt(_, counter) => {
                    let mut mutex = counter.lock().unwrap();
                    *mutex -= count;
                    if *mutex > 0 {
                        return Ok(());
                    }
                }
            },
        }
        mutex.remove(key)
    };
    if let Some(conn) = conn {
        match conn {
            Connection::Amqp(mut conn, _) => {
                conn.close().await?;
            }
            Connection::Mqtt(mut conn, _) => {
                conn.close().await?;
            }
        }
    }
    Ok(())
}

/// To get the key of the connection pool. AMQP uses the URL because each queue has its prefetch.
/// MQTT also uses the prefetch because it is the receive maximum of the whole connection.
fn conn_key(host_uri: &Url, prefetch: u16) -> String {
    match host_uri.scheme() {
        "mqtt" | "mqtts" => format!("{} {}", host_uri, prefetch),
        _ => host_uri.to_string(),
    }
}

/// To get the prefetch value or the default value.
fn prefetch_value(prefetch: Option<u16>) -> u16 {
    match prefetch {
        None | Some(0) => DEF_PREFETCH,
        Some(prefetch) => prefetch,
    }
}

/// The utility function for creating application/network control queue with the following name:
/// - `[prefix].[unit].[code].ctrl`
fn new_ctrl_queues(
    conn: &Connection,
    opts: &Options,
    prefix: &str,
) -> Result<Arc<Mutex<Queue>>, String> {
    let ctrl: Arc<Mutex<Queue>>;

    if opts.unit_id.len() == 0 {
        if opts.unit_code.len() != 0 {
            return Err("unit_id and unit_code must both empty or non-empty".to_string());
        }
    } else {
        if opts.unit_code.len() == 0 {
            return Err("unit_id and unit_code must both empty or non-empty".to_string());
        }
    }
    if opts.id.len() == 0 {
        return Err("`id` cannot be empty".to_string());
    }
    if opts.name.len() == 0 {
        return Err("`name` cannot be empty".to_string());
    }

    let unit = match opts.unit_code.len() {
        0 => "_",
        _ => opts.unit_code.as_str(),
    };

    match conn {
        Connection::Amqp(conn, _) => {
            let prefetch = prefetch_value(opts.prefetch);

            let ctrl_opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!("{}.{}.{}.ctrl", prefix, unit, opts.name.as_str()))
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false)
                    .prefetch(prefetch),
                conn,
            );
            ctrl = Arc::new(Mutex::new(Queue::new(ctrl_opts)?));
        }
        Connection::Mqtt(conn, _) => {
            let ctrl_opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!("{}.{}.{}.ctrl", prefix, unit, opts.name.as_str()))
                    .is_recv(false)
                    .reliable(true)
                    .broadcast(false)
                    .shared_prefix(opts.shared_prefix.clone()),
                conn,
            );
            ctrl = Arc::new(Mutex::new(Queue::new(ctrl_opts)?));
        }
    }

    Ok(ctrl)
}

/// The utility function for creating application/network data queues. The return tuple contains:
/// - `[prefix].[unit].[code].uldata`
/// - `[prefix].[unit].[code].dldata`
/// - `[prefix].[unit].[code].dldata-resp`: `Some` for applications and `None` for networks.
/// - `[prefix].[unit].[code].dldata-result`
fn new_data_queues(
    conn: &Connection,
    opts: &Options,
    prefix: &str,
    is_network: bool,
) -> Result<
    (
        Arc<Mutex<Queue>>,
        Arc<Mutex<Queue>>,
        Option<Arc<Mutex<Queue>>>,
        Arc<Mutex<Queue>>,
    ),
    String,
> {
    let uldata: Arc<Mutex<Queue>>;
    let dldata: Arc<Mutex<Queue>>;
    let dldata_resp: Option<Arc<Mutex<Queue>>>;
    let dldata_result: Arc<Mutex<Queue>>;

    if opts.unit_id.len() == 0 {
        if opts.unit_code.len() != 0 {
            return Err("unit_id and unit_code must both empty or non-empty".to_string());
        }
    } else {
        if opts.unit_code.len() == 0 {
            return Err("unit_id and unit_code must both empty or non-empty".to_string());
        }
    }
    if opts.id.len() == 0 {
        return Err("`id` cannot be empty".to_string());
    }
    if opts.name.len() == 0 {
        return Err("`name` cannot be empty".to_string());
    }

    let unit = match opts.unit_code.len() {
        0 => "_",
        _ => opts.unit_code.as_str(),
    };

    match conn {
        Connection::Amqp(conn, _) => {
            let prefetch = prefetch_value(opts.prefetch);

            let uldata_opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!("{}.{}.{}.uldata", prefix, unit, opts.name.as_str()))
                    .is_recv(is_network)
                    .reliable(true)
                    .persistent(opts.persistent)
                    .broadcast(false)
                    .prefetch(prefetch),
                conn,
            );
            let dldata_opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!("{}.{}.{}.dldata", prefix, unit, opts.name.as_str()))
                    .is_recv(!is_network)
                    .reliable(true)
                    .persistent(opts.persistent)
                    .broadcast(false)
                    .prefetch(prefetch),
                conn,
            );
            let dldata_resp_opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!(
                    "{}.{}.{}.dldata-resp",
                    prefix,
                    unit,
                    opts.name.as_str()
                ))
                .is_recv(is_network)
                .reliable(true)
                .persistent(opts.persistent)
                .broadcast(false)
                .prefetch(prefetch),
                conn,
            );
            let dldata_result_opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!(
                    "{}.{}.{}.dldata-result",
                    prefix,
                    unit,
                    opts.name.as_str()
                ))
                .is_recv(is_network)
                .reliable(true)
                .persistent(opts.persistent)
                .broadcast(false)
                .prefetch(prefetch),
                conn,
            );
            uldata = Arc::new(Mutex::new(Queue::new(uldata_opts)?));
            dldata = Arc::new(Mutex::new(Queue::new(dldata_opts)?));
            dldata_resp = match is_network {
                false => Some(Arc::new(Mutex::new(Queue::new(dldata_resp_opts)?))),
                true => None,
            };
            dldata_result = Arc::new(Mutex::new(Queue::new(dldata_result_opts)?));
        }
        Connection::Mqtt(conn, _) => {
            let uldata_opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!("{}.{}.{}.uldata", prefix, unit, opts.name.as_str()))
                    .is_recv(is_network)
                    .reliable(true)
                    .broadcast(false)
                    .shared_prefix(opts.shared_prefix.clone()),
                conn,
            );
            let dldata_opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!("{}.{}.{}.dldata", prefix, unit, opts.name.as_str()))
                    .is_recv(!is_network)
                    .reliable(true)
                    .broadcast(false)
                    .shared_prefix(opts.shared_prefix.clone()),
                conn,
            );
            let dldata_resp_opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!(
                    "{}.{}.{}.dldata-resp",
                    prefix,
                    unit,
                    opts.name.as_str()
                ))
                .is_recv(is_network)
                .reliable(true)
                .broadcast(false)
                .shared_prefix(opts.shared_prefix.clone()),
                conn,
            );
            let dldata_result_opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!(
                    "{}.{}.{}.dldata-result",
                    prefix,
                    unit,
                    opts.name.as_str()
                ))
                .is_recv(is_network)
                .reliable(true)
                .broadcast(false)
                .shared_prefix(opts.shared_prefix.clone()),
                conn,
            );
            uldata = Arc::new(Mutex::new(Queue::new(uldata_opts)?));
            dldata = Arc::new(Mutex::new(Queue::new(dldata_opts)?));
            dldata_resp = match is_network {
                false => Some(Arc::new(Mutex::new(Queue::new(dldata_resp_opts)?))),
                true => None,
            };
            dldata_result = Arc::new(Mutex::new(Queue::new(dldata_result_opts)?));
        }
    }

    Ok((uldata, dldata, dldata_resp, dldata_result))
}
