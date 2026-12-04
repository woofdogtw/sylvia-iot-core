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
//! - ctrl: the control messages from the broker to the network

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
    MqttQueueOptions, Queue, QueueOptions, connection::GmqConnection, queue::Status,
};
pub use sylvia_iot_corelib::msg::Format;

pub mod application;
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
#[non_exhaustive]
pub struct DataMqStatus {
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
#[non_exhaustive]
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
    /// AMQP persistent option.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persistent: Option<bool>,
    /// MQTT shared queue prefix option.
    #[serde(rename = "sharedPrefix", skip_serializing_if = "Option::is_none")]
    pub shared_prefix: Option<String>,
    /// The message format sent to the broker. Messages from the broker are decoded by their content
    /// types.
    #[serde(default)]
    pub format: Format,
    /// TLS configuration of the connection. Use `None` for the default configuration.
    #[serde(skip)]
    pub tls_config: Option<Arc<ClientConfig>>,
}

/// To display bytes as a hexadecimal string.
struct HexDisplay<'a>(&'a [u8]);

/// Support application/network host schemes.
pub const SUPPORT_SCHEMES: &'static [&'static str] = &["amqp", "amqps", "mqtt", "mqtts"];

/// The default prefetch value for AMQP and the receive maximum for MQTT.
const DEF_PREFETCH: u16 = 100;
/// The default persistent value for AMQP.
const DEF_PERSISTENT: bool = false;

impl Options {
    /// Create options with the unit and the application/network. Use empty strings of the unit for
    /// the public network.
    pub fn new(
        unit_id: impl Into<String>,
        unit_code: impl Into<String>,
        id: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        Options {
            unit_id: unit_id.into(),
            unit_code: unit_code.into(),
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    /// Set the AMQP prefetch option and the MQTT receive maximum option.
    pub fn prefetch(mut self, value: Option<u16>) -> Self {
        self.prefetch = value;
        self
    }

    /// Set the AMQP persistent option.
    pub fn persistent(mut self, value: Option<bool>) -> Self {
        self.persistent = value;
        self
    }

    /// Set the MQTT shared queue prefix option.
    pub fn shared_prefix(mut self, value: Option<String>) -> Self {
        self.shared_prefix = value;
        self
    }

    /// Set the message format sent to the broker.
    pub fn format(mut self, value: Format) -> Self {
        self.format = value;
        self
    }

    /// Set the TLS configuration of the connection.
    pub fn tls_config(mut self, value: Option<Arc<ClientConfig>>) -> Self {
        self.tls_config = value;
        self
    }
}

impl std::fmt::Display for HexDisplay<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut buf = [0u8; 1024];
        for chunk in self.0.chunks(buf.len() / 2) {
            let out = &mut buf[..chunk.len() * 2];
            hex::encode_to_slice(chunk, out).map_err(|_| std::fmt::Error)?;
            // The output only contains hexadecimal characters, so it is valid UTF-8.
            f.write_str(std::str::from_utf8(out).map_err(|_| std::fmt::Error)?)?;
        }
        Ok(())
    }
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

/// The utility function for creating application/network queue. The return tuple contains:
/// - `[prefix].[unit].[code].uldata`
/// - `[prefix].[unit].[code].dldata`
/// - `[prefix].[unit].[code].dldata-resp`: `Some` for applications and `None` for networks.
/// - `[prefix].[unit].[code].dldata-result`
/// - `[prefix].[unit].[code].ctrl`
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
        Option<Arc<Mutex<Queue>>>,
    ),
    String,
> {
    let uldata: Arc<Mutex<Queue>>;
    let dldata: Arc<Mutex<Queue>>;
    let dldata_resp: Option<Arc<Mutex<Queue>>>;
    let dldata_result: Arc<Mutex<Queue>>;
    let ctrl: Option<Arc<Mutex<Queue>>>;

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
            let persistent = match opts.persistent {
                None => DEF_PERSISTENT,
                Some(persistent) => persistent,
            };

            let uldata_opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!("{}.{}.{}.uldata", prefix, unit, opts.name.as_str()))
                    .is_recv(!is_network)
                    .reliable(true)
                    .persistent(persistent)
                    .broadcast(false)
                    .prefetch(prefetch),
                conn,
            );
            let dldata_opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!("{}.{}.{}.dldata", prefix, unit, opts.name.as_str()))
                    .is_recv(is_network)
                    .reliable(true)
                    .persistent(persistent)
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
                .is_recv(!is_network)
                .reliable(true)
                .persistent(persistent)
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
                .is_recv(!is_network)
                .reliable(true)
                .persistent(persistent)
                .broadcast(false)
                .prefetch(prefetch),
                conn,
            );
            let ctrl_opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!("{}.{}.{}.ctrl", prefix, unit, opts.name.as_str()))
                    .is_recv(true)
                    .reliable(true)
                    .persistent(persistent)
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
            ctrl = match is_network {
                false => None,
                true => Some(Arc::new(Mutex::new(Queue::new(ctrl_opts)?))),
            };
        }
        Connection::Mqtt(conn, _) => {
            let uldata_opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!("{}.{}.{}.uldata", prefix, unit, opts.name.as_str()))
                    .is_recv(!is_network)
                    .reliable(true)
                    .broadcast(false)
                    .shared_prefix(opts.shared_prefix.clone()),
                conn,
            );
            let dldata_opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!("{}.{}.{}.dldata", prefix, unit, opts.name.as_str()))
                    .is_recv(is_network)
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
                .is_recv(!is_network)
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
                .is_recv(!is_network)
                .reliable(true)
                .broadcast(false)
                .shared_prefix(opts.shared_prefix.clone()),
                conn,
            );
            let ctrl_opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!("{}.{}.{}.ctrl", prefix, unit, opts.name.as_str()))
                    .is_recv(true)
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
            ctrl = match is_network {
                false => None,
                true => Some(Arc::new(Mutex::new(Queue::new(ctrl_opts)?))),
            };
        }
    }

    Ok((uldata, dldata, dldata_resp, dldata_result, ctrl))
}

/// To serialize bytes as a hexadecimal string without allocating the whole string.
fn serialize_hex<S: serde::Serializer>(data: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&HexDisplay(data))
}
