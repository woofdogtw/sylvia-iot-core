use std::{
    collections::HashMap,
    error::Error as StdError,
    str::{self, FromStr},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use regex::Regex;
use rumqttc::{
    AckMode, AsyncClient as RumqttConnection, Broker, ClientError, Event as RumqttEvent, EventLoop,
    MqttOptions as RumqttOption, Packet, Publish, SessionMode, TlsConfiguration, Transport,
};
use rustls::ClientConfig;
use tokio::{
    sync::{broadcast, watch},
    task::{self, JoinHandle},
    time,
};

use super::uri::{MQTTScheme, MQTTUri};
use crate::{
    ERROR_CAPACITY, ID_SIZE, StatusCell,
    connection::{EventHandler, GmqConnection, Status},
    randomstring,
};

/// Manages a MQTT connection.
#[derive(Clone)]
pub struct MqttConnection {
    /// Options of the connection.
    pub(super) opts: InnerOptions,
    /// Connection status.
    status: StatusCell<Status>,
    /// The sender of connection errors.
    errors: broadcast::Sender<Arc<dyn StdError + Send + Sync>>,
    /// Hold the connection instance.
    conn: Arc<Mutex<Option<RumqttConnection>>>,
    /// Event handlers.
    handlers: Arc<Mutex<HashMap<String, Arc<dyn EventHandler>>>>,
    /// Maximum outgoing packet size in bytes, the smaller one of the option and the broker limit.
    max_outgoing_size: Arc<Mutex<usize>>,
    /// The generation of the broker session. It changes when the broker starts a new session.
    session_gen: Arc<AtomicU64>,
    /// Publish packet handlers. The key is **the queue name**.
    ///
    /// Because MQTT is connection-driven, the receiver [`crate::MqttQueue`] queues must register a
    /// handler to receive Publish packets.
    packet_handlers: Arc<Mutex<HashMap<String, Arc<dyn PacketHandler>>>>,
    /// The event loop to manage and monitor the connection instance.
    ev_loop: Arc<Mutex<Option<JoinHandle<()>>>>,
}

/// The connection options.
#[non_exhaustive]
pub struct MqttConnectionOptions {
    /// Connection URI. Use `mqtt|mqtts://username:password@host:port` format.
    ///
    /// Default is `mqtt://localhost`.
    pub uri: String,
    /// Connection timeout in milliseconds.
    ///
    /// Default or zero value is `3000`.
    pub connect_timeout_millis: u64,
    /// Time in milliseconds from disconnection to reconnection.
    ///
    /// Default or zero value is `1000`.
    pub reconnect_millis: u64,
    /// Client identifier. Use `None` to generate a random client identifier.
    pub client_id: Option<String>,
    /// Clean session flag. `false` keeps the session in the broker for reconnection. The first
    /// connection always starts a new session because the local session state is in memory.
    ///
    /// **Note**: this is not stable.
    pub clean_session: bool,
    /// Maximum packet size in bytes for both incoming and outgoing packets. Packets exceeding this
    /// limit will cause the connection to be closed and reconnected. The outgoing limit is also
    /// limited by the broker.
    ///
    /// Default or zero value is `1048576` (1 MiB).
    pub max_packet_size: usize,
    /// The maximum number of received QoS 1 messages that are not acknowledged. The broker stops
    /// sending messages until the receivers call [`crate::queue::Message::ack`].
    ///
    /// Default or zero value uses the broker limit.
    pub receive_maximum: u16,
    /// TLS configuration for `mqtts`. Use `None` for the default configuration.
    pub tls_config: Option<Arc<ClientConfig>>,
}

/// Packet handler definitions.
pub(super) trait PacketHandler: Send + Sync {
    /// For **Publish** packets. Use the `client` to acknowledge the packet.
    fn on_publish(&self, client: RumqttConnection, packet: Publish);
}

/// The validated options for management.
#[derive(Clone)]
pub(super) struct InnerOptions {
    /// The formatted URI resource.
    uri: MQTTUri,
    /// Connection timeout in milliseconds.
    connect_timeout_millis: u64,
    /// Time in milliseconds from disconnection to reconnection.
    reconnect_millis: u64,
    /// Client identifier.
    client_id: String,
    /// Clean session flag.
    clean_session: bool,
    /// Maximum packet size in bytes.
    max_packet_size: usize,
    /// The maximum number of received QoS 1 messages that are not acknowledged.
    receive_maximum: u16,
    /// TLS configuration.
    tls_config: Option<Arc<ClientConfig>>,
}

/// Default connect timeout in milliseconds.
const DEF_CONN_TIMEOUT_MS: u64 = 3000;
/// Default reconnect time in milliseconds.
const DEF_RECONN_TIME_MS: u64 = 1000;
/// Default maximum packet size in bytes.
const DEF_MAX_PACKET_SIZE: usize = 1024 * 1024;
/// The accepted pattern of the client identifier.
const CLIENT_ID_PATTERN: &'static str = "^[0-9A-Za-z-]{1,23}$";

impl MqttConnection {
    /// Create a connection instance.
    pub fn new(opts: MqttConnectionOptions) -> Result<MqttConnection, String> {
        let uri = MQTTUri::from_str(opts.uri.as_str())?;
        let max_packet_size = match opts.max_packet_size {
            0 => DEF_MAX_PACKET_SIZE,
            _ => opts.max_packet_size,
        };

        Ok(MqttConnection {
            opts: InnerOptions {
                uri,
                connect_timeout_millis: match opts.connect_timeout_millis {
                    0 => DEF_CONN_TIMEOUT_MS,
                    _ => opts.connect_timeout_millis,
                },
                reconnect_millis: match opts.reconnect_millis {
                    0 => DEF_RECONN_TIME_MS,
                    _ => opts.reconnect_millis,
                },
                client_id: match opts.client_id {
                    None => format!("general-mq-{}", randomstring(12)),
                    Some(client_id) => {
                        let re = Regex::new(CLIENT_ID_PATTERN).unwrap();
                        if !re.is_match(client_id.as_str()) {
                            return Err(format!("client_id is not match {}", CLIENT_ID_PATTERN));
                        }
                        client_id
                    }
                },
                clean_session: opts.clean_session,
                max_packet_size,
                receive_maximum: opts.receive_maximum,
                tls_config: opts.tls_config,
            },
            status: StatusCell::new(Status::Closed),
            errors: broadcast::channel(ERROR_CAPACITY).0,
            conn: Arc::new(Mutex::new(None)),
            max_outgoing_size: Arc::new(Mutex::new(max_packet_size)),
            session_gen: Arc::new(AtomicU64::new(0)),
            handlers: Arc::new(Mutex::new(HashMap::<String, Arc<dyn EventHandler>>::new())),
            packet_handlers: Arc::new(Mutex::new(HashMap::<String, Arc<dyn PacketHandler>>::new())),
            ev_loop: Arc::new(Mutex::new(None)),
        })
    }

    /// To add a packet handler for [`crate::MqttQueue`]. The `name` is **the queue name**.
    pub(super) fn add_packet_handler(&self, name: &str, handler: Arc<dyn PacketHandler>) {
        self.packet_handlers
            .lock()
            .unwrap()
            .insert(name.to_string(), handler);
    }

    /// To remove a packet handler. The `name` is **the queue name**.
    pub(super) fn remove_packet_handler(&self, name: &str) {
        self.packet_handlers.lock().unwrap().remove(name);
    }

    /// To get the maximum outgoing packet size in bytes.
    pub(super) fn max_outgoing_size(&self) -> usize {
        *self.max_outgoing_size.lock().unwrap()
    }

    /// To get the generation of the broker session.
    pub(super) fn session_gen(&self) -> u64 {
        self.session_gen.load(Ordering::Relaxed)
    }

    /// To get the connection timeout in milliseconds.
    pub(super) fn connect_timeout_millis(&self) -> u64 {
        self.opts.connect_timeout_millis
    }

    /// To get the raw MQTT connection instance for topic operations such as subscribe or publish.
    pub(super) fn get_raw_connection(&self) -> Option<RumqttConnection> {
        match self.conn.lock().unwrap().as_ref() {
            None => None,
            Some(conn) => Some(conn.clone()),
        }
    }
}

#[async_trait]
impl GmqConnection for MqttConnection {
    fn status(&self) -> Status {
        self.status.get()
    }

    fn status_watch(&self) -> watch::Receiver<Status> {
        self.status.subscribe()
    }

    fn subscribe_errors(&self) -> broadcast::Receiver<Arc<dyn StdError + Send + Sync>> {
        self.errors.subscribe()
    }

    fn add_handler(&mut self, handler: Arc<dyn EventHandler>) -> String {
        let id = randomstring(ID_SIZE);
        self.handlers.lock().unwrap().insert(id.clone(), handler);
        id
    }

    fn remove_handler(&mut self, id: &str) {
        self.handlers.lock().unwrap().remove(id);
    }

    fn connect(&mut self) -> Result<(), Box<dyn StdError>> {
        {
            let mut task_handle_mutex = self.ev_loop.lock().unwrap();
            if (*task_handle_mutex).is_some() {
                return Ok(());
            }
            // Keep one event loop for reconnection, which keeps the local session state.
            let (client, event_loop) = RumqttConnection::builder(rumqtt_options(&self.opts))
                .capacity(10)
                .try_build()?;
            self.status.set(Status::Connecting);
            *task_handle_mutex = Some(create_event_loop(self, client, event_loop));
        }
        Ok(())
    }

    async fn close(&mut self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let mut handle = match { self.ev_loop.lock().unwrap().take() } {
            None => return Ok(()),
            Some(handle) => handle,
        };
        self.status.set(Status::Closing);

        // Enqueue a clean DISCONNECT so the broker deregisters this client (including shared
        // subscriptions) immediately, then let the event loop actually put it on the wire before
        // the task ends. Aborting the task first (as before) left the DISCONNECT queued and never
        // sent, so the broker only dropped us after a delayed TCP-close detection.
        let conn = { self.conn.lock().unwrap().take() };
        let mut result: Result<(), ClientError> = Ok(());
        if let Some(conn) = conn {
            result = conn.disconnect().await;
        }

        // The event loop sends the DISCONNECT and then exits on the resulting connection error.
        // Wait for it to finish, but bound the wait and abort as a fallback so close() never hangs.
        if time::timeout(
            Duration::from_millis(self.opts.connect_timeout_millis),
            &mut handle,
        )
        .await
        .is_err()
        {
            handle.abort();
        }

        self.status.set(Status::Closed);
        let handlers = { (*self.handlers.lock().unwrap()).clone() };
        for (id, handler) in handlers {
            let conn = Arc::new(self.clone());
            task::spawn(async move {
                handler.on_status(id.clone(), conn, Status::Closed).await;
            });
        }

        result?;
        Ok(())
    }
}

impl MqttConnectionOptions {
    /// Create options with the connection URI.
    pub fn new(uri: impl Into<String>) -> Self {
        MqttConnectionOptions {
            uri: uri.into(),
            ..Default::default()
        }
    }

    /// Set the connection timeout in milliseconds.
    pub fn connect_timeout_millis(mut self, value: u64) -> Self {
        self.connect_timeout_millis = value;
        self
    }

    /// Set the time in milliseconds from disconnection to reconnection.
    pub fn reconnect_millis(mut self, value: u64) -> Self {
        self.reconnect_millis = value;
        self
    }

    /// Set the client identifier.
    pub fn client_id(mut self, value: Option<String>) -> Self {
        self.client_id = value;
        self
    }

    /// Set the clean session flag.
    pub fn clean_session(mut self, value: bool) -> Self {
        self.clean_session = value;
        self
    }

    /// Set the maximum packet size in bytes.
    pub fn max_packet_size(mut self, value: usize) -> Self {
        self.max_packet_size = value;
        self
    }

    /// Set the maximum number of received QoS 1 messages that are not acknowledged.
    pub fn receive_maximum(mut self, value: u16) -> Self {
        self.receive_maximum = value;
        self
    }

    /// Set the TLS configuration.
    pub fn tls_config(mut self, value: Option<Arc<ClientConfig>>) -> Self {
        self.tls_config = value;
        self
    }
}

impl Default for MqttConnectionOptions {
    fn default() -> Self {
        MqttConnectionOptions {
            uri: "mqtt://localhost".to_string(),
            connect_timeout_millis: DEF_CONN_TIMEOUT_MS,
            reconnect_millis: DEF_RECONN_TIME_MS,
            client_id: None,
            clean_session: true,
            max_packet_size: DEF_MAX_PACKET_SIZE,
            receive_maximum: 0,
            tls_config: None,
        }
    }
}

/// To create an event loop runtime task.
fn create_event_loop(
    conn: &MqttConnection,
    client: RumqttConnection,
    mut event_loop: EventLoop,
) -> JoinHandle<()> {
    let this = Arc::new(conn.clone());
    task::spawn(async move {
        loop {
            match this.status() {
                Status::Closing | Status::Closed => break,
                Status::Connecting | Status::Connected => {
                    let mut to_disconnected = false;
                    loop {
                        match event_loop.poll().await {
                            Err(e) => {
                                match this.status() {
                                    Status::Closing | Status::Closed => {}
                                    status => {
                                        to_disconnected = status == Status::Connected;
                                        let _ = this.errors.send(Arc::new(e));
                                    }
                                }
                                break;
                            }
                            Ok(event) => {
                                let packet = match event {
                                    RumqttEvent::Incoming(packet) => packet,
                                    _ => continue,
                                };
                                match packet {
                                    Packet::Publish(packet) => {
                                        let handler = match this.status() {
                                            Status::Connected => {
                                                let handlers = this.packet_handlers.lock().unwrap();
                                                str::from_utf8(&packet.topic)
                                                    .ok()
                                                    .and_then(|topic| handlers.get(topic))
                                                    .cloned()
                                            }
                                            _ => None,
                                        };
                                        match handler {
                                            // Acknowledge to drop the message, or the broker stops
                                            // sending messages after reaching the receive maximum.
                                            None => {
                                                let _ = client.try_ack(&packet);
                                            }
                                            Some(handler) => {
                                                handler.on_publish(client.clone(), packet)
                                            }
                                        }
                                    }
                                    Packet::ConnAck(connack) => {
                                        if !connack.session_present {
                                            this.session_gen.fetch_add(1, Ordering::Relaxed);
                                        }
                                        if !this.opts.clean_session {
                                            event_loop.options.set_clean_start(false);
                                        }
                                        let broker_max = connack
                                            .properties
                                            .and_then(|props| props.max_packet_size)
                                            .and_then(|size| usize::try_from(size).ok());
                                        *this.max_outgoing_size.lock().unwrap() = match broker_max {
                                            Some(size) if size < this.opts.max_packet_size => size,
                                            _ => this.opts.max_packet_size,
                                        };
                                        let status = this.status();
                                        if status == Status::Closing || status == Status::Closed {
                                            break;
                                        }
                                        let mut to_connected = false;
                                        if status != Status::Connected {
                                            // Keep the client before notifying the status for
                                            // queues to subscribe topics.
                                            *this.conn.lock().unwrap() = Some(client.clone());
                                            if !this.status.set_if(Status::Connected, |s| {
                                                s != Status::Closing && s != Status::Closed
                                            }) {
                                                break;
                                            }
                                            to_connected = true;
                                        }

                                        if to_connected {
                                            let handlers =
                                                { (*this.handlers.lock().unwrap()).clone() };
                                            for (id, handler) in handlers {
                                                let conn = this.clone();
                                                task::spawn(async move {
                                                    handler
                                                        .on_status(
                                                            id.clone(),
                                                            conn,
                                                            Status::Connected,
                                                        )
                                                        .await;
                                                });
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    if !this.status.set_if(Status::Disconnected, |s| {
                        s != Status::Closing && s != Status::Closed
                    }) {
                        continue;
                    }
                    let _ = this.conn.lock().unwrap().take();

                    if to_disconnected {
                        let handlers = { (*this.handlers.lock().unwrap()).clone() };
                        for (id, handler) in handlers {
                            let conn = this.clone();
                            task::spawn(async move {
                                handler
                                    .on_status(id.clone(), conn, Status::Disconnected)
                                    .await;
                            });
                        }
                    }
                    time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                    if !this.status.set_if(Status::Connecting, |s| {
                        s != Status::Closing && s != Status::Closed
                    }) {
                        continue;
                    }
                    if to_disconnected {
                        let handlers = { (*this.handlers.lock().unwrap()).clone() };
                        for (id, handler) in handlers {
                            let conn = this.clone();
                            task::spawn(async move {
                                handler
                                    .on_status(id.clone(), conn, Status::Connecting)
                                    .await;
                            });
                        }
                    }
                }
                Status::Disconnected => {
                    this.status.set(Status::Connecting);
                }
            }
        }
    })
}

/// To build rumqttc options.
fn rumqtt_options(opts: &InnerOptions) -> RumqttOption {
    let broker = Broker::tcp(opts.uri.host.as_str(), opts.uri.port);
    let mut rumqtt_opts = RumqttOption::new(opts.client_id.as_str(), broker);
    rumqtt_opts
        .set_credentials(opts.uri.username.as_str(), opts.uri.password.clone())
        .set_max_packet_size(Some(
            u32::try_from(opts.max_packet_size).unwrap_or(u32::MAX),
        ))
        .set_ack_mode(AckMode::Manual)
        .set_connect_timeout(Duration::from_millis(opts.connect_timeout_millis));
    match opts.clean_session {
        true => rumqtt_opts.set_session_mode(SessionMode::Clean),
        // Start a new persistent session because the local session state is empty. Reconnections
        // resume the session after the first CONNACK.
        false => rumqtt_opts
            .set_session_mode(SessionMode::Persistent)
            .set_clean_start(true),
    };
    if opts.receive_maximum > 0 {
        rumqtt_opts.set_receive_maximum(Some(opts.receive_maximum));
    }
    if opts.uri.scheme == MQTTScheme::MQTTS {
        let tls = match opts.tls_config.as_ref() {
            None => TlsConfiguration::default(),
            Some(config) => TlsConfiguration::Rustls(config.clone()),
        };
        rumqtt_opts.set_transport(Transport::Tls(tls));
    }
    rumqtt_opts
}
