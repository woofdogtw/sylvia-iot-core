use std::{
    error::Error as StdError,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use rumqttc::{
    AsyncClient as RumqttConnection, ClientError as RumqttError, PubAckReason, Publish,
    PublishOptions, PublishProperties, PublishResult, QoS,
};
use tokio::{
    sync::{broadcast, watch},
    task::{self, JoinHandle},
    time,
};

use super::connection::{MqttConnection, PacketHandler};
use crate::{
    ERROR_CAPACITY, Error, SharedError, StatusCell,
    connection::{GmqConnection, Status as ConnStatus},
    queue::{
        EventHandler, GmqQueue, Message, MessageHandler, MsgProps, QUEUE_NAME_PATTERN, Status,
        name_validate,
    },
};

/// Manages a MQTT queue.
#[derive(Clone)]
pub struct MqttQueue {
    /// Options of the queue.
    opts: Arc<MqttQueueOptions>,
    /// The topic of the queue.
    topic: Arc<str>,
    /// The associated [`crate::MqttConnection`].
    conn: Arc<MqttConnection>,
    /// Queue status.
    status: StatusCell<Status>,
    /// The sender of queue errors.
    errors: broadcast::Sender<Arc<dyn StdError + Send + Sync>>,
    /// The event handler.
    handler: Arc<Mutex<Option<Arc<dyn EventHandler>>>>,
    /// The message handler.
    msg_handler: Arc<Mutex<Option<Arc<dyn MessageHandler>>>>,
    /// The event loop to manage and monitor the connection.
    ev_loop: Arc<Mutex<Option<JoinHandle<()>>>>,
}

/// The queue options.
#[derive(Clone)]
#[non_exhaustive]
pub struct MqttQueueOptions {
    /// The queue name that is used to map a MQTT topic.
    ///
    /// The pattern is [`QUEUE_NAME_PATTERN`].
    pub name: String,
    /// `true` for the receiver and `false` for the sender.
    pub is_recv: bool,
    /// Reliable by using QoS 1.
    pub reliable: bool,
    /// `true` for broadcast and `false` for unicast.
    ///
    /// **Note**: the unicast queue relies on **shared queue**. See the `shared_prefix` option.
    pub broadcast: bool,
    /// Time in milliseconds from disconnection to reconnection.
    ///
    /// Default or zero value is `1000`.
    pub reconnect_millis: u64,
    /// Used for `broadcast=false`.
    pub shared_prefix: Option<String>,
    /// Time in milliseconds to wait for the PUBACK of a reliable sender.
    ///
    /// Default or zero value is `10000`.
    pub confirm_timeout_millis: u64,
}

/// The MQTT [`Message`] implementation.
pub struct MqttMessage {
    /// The associated [`crate::MqttConnection`].
    conn: Arc<MqttConnection>,
    /// The client that receives the packet to send the acknowledgement.
    client: RumqttConnection,
    /// Hold the [`rumqttc::Publish`] instance.
    packet: Publish,
    /// The broker session generation when receiving the packet.
    session_gen: u64,
    /// The packet has been acknowledged.
    acked: AtomicBool,
}

/// Default reconnect time in milliseconds.
const DEF_RECONN_TIME_MS: u64 = 1000;
/// Default PUBACK timeout in milliseconds.
const DEF_CONFIRM_TIMEOUT_MS: u64 = 10000;

impl MqttQueue {
    /// Create a queue instance.
    pub fn new(opts: MqttQueueOptions, conn: &MqttConnection) -> Result<MqttQueue, String> {
        let name = opts.name.as_str();
        if name.len() == 0 {
            return Err("queue name cannot be empty".to_string());
        } else if !name_validate(name) {
            return Err(format!(
                "queue name {} is not match {}",
                name, QUEUE_NAME_PATTERN
            ));
        }
        let mut opts = opts;
        if opts.reconnect_millis == 0 {
            opts.reconnect_millis = DEF_RECONN_TIME_MS;
        }
        if opts.confirm_timeout_millis == 0 {
            opts.confirm_timeout_millis = DEF_CONFIRM_TIMEOUT_MS;
        }
        let topic = gen_topic(&opts);

        Ok(MqttQueue {
            opts: Arc::new(opts),
            topic: Arc::from(topic),
            conn: Arc::new(conn.clone()),
            status: StatusCell::new(Status::Closed),
            errors: broadcast::channel(ERROR_CAPACITY).0,
            handler: Arc::new(Mutex::new(None)),
            msg_handler: Arc::new(Mutex::new(None)),
            ev_loop: Arc::new(Mutex::new(None)),
        })
    }

    /// To check if the message can be sent without exceeding the maximum packet size. This can be
    /// used before spawning a task to send the message.
    pub fn check_msg_size(&self, payload_len: usize, props: &MsgProps) -> Result<(), Error> {
        let topic_len = self.topic().len();
        let max = self.conn.max_outgoing_size();
        let size = publish_packet_size(topic_len, props_len(props), payload_len, self.qos());
        match size > max {
            false => Ok(()),
            true => Err(Error::PacketTooLarge),
        }
    }

    /// To get the associated connection status.
    fn conn_status(&self) -> ConnStatus {
        self.conn.status()
    }

    /// To get the event handler.
    fn handler(&self) -> Option<Arc<dyn EventHandler>> {
        self.handler.lock().unwrap().clone()
    }

    /// To get the message handler.
    fn msg_handler(&self) -> Option<Arc<dyn MessageHandler>> {
        self.msg_handler.lock().unwrap().clone()
    }

    /// The error handling.
    fn on_error(&self, err: Box<dyn StdError + Send + Sync>) {
        let err: Arc<dyn StdError + Send + Sync> = Arc::from(err);
        let _ = self.errors.send(err.clone());
        let handler = { (*self.handler.lock().unwrap()).clone() };
        if let Some(handler) = handler {
            let q = Arc::new(self.clone());
            task::spawn(async move {
                handler.on_error(q, Box::new(SharedError(err))).await;
            });
        }
    }

    /// To get the associated topic.
    fn topic(&self) -> &str {
        &self.topic
    }

    /// To get the associated QoS.
    fn qos(&self) -> QoS {
        match self.opts.reliable {
            false => QoS::AtMostOnce,
            true => QoS::AtLeastOnce,
        }
    }
}

#[async_trait]
impl GmqQueue for MqttQueue {
    fn name(&self) -> &str {
        self.opts.name.as_str()
    }

    fn is_recv(&self) -> bool {
        self.opts.is_recv
    }

    fn status(&self) -> Status {
        self.status.get()
    }

    fn status_watch(&self) -> watch::Receiver<Status> {
        self.status.subscribe()
    }

    fn subscribe_errors(&self) -> broadcast::Receiver<Arc<dyn StdError + Send + Sync>> {
        self.errors.subscribe()
    }

    fn set_handler(&mut self, handler: Arc<dyn EventHandler>) {
        *self.handler.lock().unwrap() = Some(handler);
    }

    fn clear_handler(&mut self) {
        let _ = (*self.handler.lock().unwrap()).take();
    }

    fn set_msg_handler(&mut self, handler: Arc<dyn MessageHandler>) {
        *self.msg_handler.lock().unwrap() = Some(handler);
    }

    fn connect(&mut self) -> Result<(), Box<dyn StdError>> {
        if self.opts.is_recv && self.msg_handler().is_none() {
            return Err(Box::new(Error::NoMsgHandler));
        }

        {
            let mut task_handle_mutex = self.ev_loop.lock().unwrap();
            if (*task_handle_mutex).is_some() {
                return Ok(());
            }
            self.status.set(Status::Connecting);
            *task_handle_mutex = Some(create_event_loop(self));
        }
        Ok(())
    }

    async fn close(&mut self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        match { self.ev_loop.lock().unwrap().take() } {
            None => return Ok(()),
            Some(handle) => handle.abort(),
        }
        self.status.set(Status::Closing);

        self.conn.remove_packet_handler(self.opts.name.as_str());
        let raw_conn = self.conn.get_raw_connection();

        let mut result: Result<(), RumqttError> = Ok(());
        if let Some(raw_conn) = raw_conn {
            result = raw_conn.unsubscribe(self.topic()).await;
        }

        self.status.set(Status::Closed);
        if let Some(handler) = { (*self.handler.lock().unwrap()).clone() } {
            let queue = Arc::new(self.clone());
            task::spawn(async move {
                handler.on_status(queue, Status::Closed).await;
            });
        }

        result?;
        Ok(())
    }

    async fn send_msg(
        &self,
        payload: Vec<u8>,
        props: MsgProps,
    ) -> Result<(), Box<dyn StdError + Send + Sync>> {
        if self.opts.is_recv {
            return Err(Box::new(Error::QueueIsReceiver));
        }
        // rumqttc closes the connection when writing an oversized packet, and the messages pending in
        // the connection will be lost.
        self.check_msg_size(payload.len(), &props)?;
        if self.status() != Status::Connected {
            return Err(Box::new(Error::NotConnected));
        }

        let raw_conn = match self.conn.get_raw_connection() {
            None => return Err(Box::new(Error::NotConnected)),
            Some(raw_conn) => raw_conn,
        };

        let mut options = PublishOptions::new(self.qos());
        if props.content_type.is_some() || props.headers.len() > 0 {
            options = options.properties(PublishProperties {
                content_type: props.content_type,
                user_properties: props.headers,
                ..Default::default()
            });
        }
        if !self.opts.reliable {
            raw_conn.publish(self.topic(), payload, options).await?;
            return Ok(());
        }

        let notice = raw_conn
            .publish_tracked(self.topic(), payload, options)
            .await?;
        let timeout = Duration::from_millis(self.opts.confirm_timeout_millis);
        let reason = match time::timeout(timeout, notice.wait_async()).await {
            Err(_) => return Err(Box::new(Error::ConfirmTimeout)),
            Ok(Err(_)) => return Err(Box::new(Error::ConnectionLost)),
            Ok(Ok(PublishResult::Qos1(puback))) => puback.reason,
            Ok(Ok(_)) => return Ok(()),
        };
        match reason {
            PubAckReason::Success => Ok(()),
            // Broadcast messages without receivers are not errors.
            PubAckReason::NoMatchingSubscribers if self.opts.broadcast => Ok(()),
            PubAckReason::NoMatchingSubscribers => Err(Box::new(Error::Unroutable)),
            _ => Err(Box::new(Error::Nacked)),
        }
    }
}

impl PacketHandler for MqttQueue {
    fn on_publish(&self, client: RumqttConnection, packet: Publish) {
        match self.msg_handler() {
            None => {
                let _ = client.try_ack(&packet);
            }
            Some(handler) => {
                let this = Arc::new(self.clone());
                let message = MqttMessage {
                    conn: self.conn.clone(),
                    client,
                    packet,
                    session_gen: self.conn.session_gen(),
                    acked: AtomicBool::new(false),
                };
                task::spawn(async move {
                    handler.on_message(this, Box::new(message)).await;
                });
            }
        }
    }
}

impl MqttQueueOptions {
    /// Create options with the queue name.
    pub fn new(name: impl Into<String>) -> Self {
        MqttQueueOptions {
            name: name.into(),
            ..Default::default()
        }
    }

    /// Set `true` for the receiver and `false` for the sender.
    pub fn is_recv(mut self, value: bool) -> Self {
        self.is_recv = value;
        self
    }

    /// Set the reliable flag.
    pub fn reliable(mut self, value: bool) -> Self {
        self.reliable = value;
        self
    }

    /// Set `true` for broadcast and `false` for unicast.
    pub fn broadcast(mut self, value: bool) -> Self {
        self.broadcast = value;
        self
    }

    /// Set the time in milliseconds from disconnection to reconnection.
    pub fn reconnect_millis(mut self, value: u64) -> Self {
        self.reconnect_millis = value;
        self
    }

    /// Set the shared queue prefix.
    pub fn shared_prefix(mut self, value: Option<String>) -> Self {
        self.shared_prefix = value;
        self
    }

    /// Set the time in milliseconds to wait for the PUBACK of a reliable sender.
    pub fn confirm_timeout_millis(mut self, value: u64) -> Self {
        self.confirm_timeout_millis = value;
        self
    }
}

impl Default for MqttQueueOptions {
    fn default() -> Self {
        MqttQueueOptions {
            name: "".to_string(),
            is_recv: false,
            reliable: false,
            broadcast: false,
            reconnect_millis: DEF_RECONN_TIME_MS,
            shared_prefix: None,
            confirm_timeout_millis: DEF_CONFIRM_TIMEOUT_MS,
        }
    }
}

#[async_trait]
impl Message for MqttMessage {
    fn payload(&self) -> &[u8] {
        self.packet.payload.as_ref()
    }

    fn content_type(&self) -> Option<&str> {
        self.packet
            .properties
            .as_ref()
            .and_then(|props| props.content_type.as_deref())
    }

    fn headers(&self) -> Vec<(&str, &str)> {
        match self.packet.properties.as_ref() {
            None => vec![],
            Some(props) => props
                .user_properties
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .collect(),
        }
    }

    async fn ack(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        self.send_ack().await
    }

    /// MQTT has no negative acknowledgement to requeue messages, so this acknowledges and drops the
    /// message to release the receive quota.
    async fn nack(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        self.send_ack().await
    }
}

impl MqttMessage {
    /// To acknowledge the packet once. rumqttc closes the connection for the acknowledgement of a
    /// packet that is not in the current session, so skip it after the broker starts a new session.
    async fn send_ack(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        if self.acked.swap(true, Ordering::Relaxed) {
            return Ok(());
        }
        if self.conn.status() != ConnStatus::Connected
            || self.conn.session_gen() != self.session_gen
        {
            return Ok(());
        }
        self.client.ack(&self.packet).await?;
        Ok(())
    }
}

/// To create an event loop runtime task.
fn create_event_loop(queue: &MqttQueue) -> JoinHandle<()> {
    let this = Arc::new(queue.clone());
    task::spawn(async move {
        loop {
            match this.status() {
                Status::Closing | Status::Closed => break,
                Status::Connecting => {
                    if this.conn_status() != ConnStatus::Connected {
                        let mut conn_status = this.conn.status_watch();
                        let _ = conn_status.wait_for(|s| *s == ConnStatus::Connected).await;
                        continue;
                    }

                    if this.opts.is_recv {
                        this.conn
                            .add_packet_handler(this.opts.name.as_str(), this.clone());
                        let raw_conn = this.conn.get_raw_connection();
                        if let Some(raw_conn) = raw_conn {
                            if let Err(e) = subscribe(&this, &raw_conn).await {
                                this.conn.remove_packet_handler(this.opts.name.as_str());
                                this.on_error(e);
                                time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                    .await;
                                continue;
                            }
                        } else {
                            time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                            continue;
                        }
                    }

                    this.status.set(Status::Connected);
                    if let Some(handler) = this.handler() {
                        let queue = this.clone();
                        task::spawn(async move {
                            handler.on_status(queue, Status::Connected).await;
                        });
                    }
                }
                Status::Connected => {
                    let mut conn_status = this.conn.status_watch();
                    let _ = conn_status.wait_for(|s| *s != ConnStatus::Connected).await;
                    if let Some(handler) = this.handler() {
                        let queue = this.clone();
                        task::spawn(async move {
                            handler.on_status(queue, Status::Connecting).await;
                        });
                    }
                    this.status.set(Status::Connecting);
                }
                Status::Disconnected => {
                    this.status.set(Status::Connecting);
                }
            }
        }
    })
}

/// To subscribe the topic and wait for the SUBACK.
async fn subscribe(
    queue: &MqttQueue,
    raw_conn: &RumqttConnection,
) -> Result<(), Box<dyn StdError + Send + Sync>> {
    let notice = raw_conn
        .subscribe_tracked(queue.topic(), queue.qos())
        .await?;
    let timeout = Duration::from_millis(queue.conn.connect_timeout_millis());
    match time::timeout(timeout, notice.wait_completion_async()).await {
        Err(_) => Err(Box::new(Error::ConfirmTimeout)),
        Ok(result) => Ok(result?),
    }
}

/// To generate the topic of the queue.
fn gen_topic(opts: &MqttQueueOptions) -> String {
    if opts.is_recv && !opts.broadcast {
        if let Some(prefix) = opts.shared_prefix.as_ref() {
            return format!("{}{}", prefix.as_str(), opts.name.as_str());
        }
    }
    opts.name.clone()
}

/// To calculate the length of the properties in the same way as rumqttc.
fn props_len(props: &MsgProps) -> usize {
    // Content type: identifier (1 byte) + string length (2 bytes) + string.
    let content_type_len = props.content_type.as_ref().map_or(0, |ct| 1 + 2 + ct.len());
    // User property: identifier (1 byte) + key length (2 bytes) + key + value length (2 bytes) +
    // value.
    let headers_len: usize = props
        .headers
        .iter()
        .map(|(name, value)| 1 + 2 + name.len() + 2 + value.len())
        .sum();
    content_type_len + headers_len
}

/// To calculate the size of the Publish packet in the same way as rumqttc.
fn publish_packet_size(topic_len: usize, props_len: usize, payload_len: usize, qos: QoS) -> usize {
    // Topic length (2 bytes) + topic + packet identifier (QoS > 0) + properties length + properties
    // + payload.
    let len = 2
        + topic_len
        + var_int_len(props_len)
        + props_len
        + payload_len
        + match qos {
            QoS::AtMostOnce => 0,
            _ => 2,
        };
    // Fixed header (1 byte) + the Remaining Length field.
    1 + var_int_len(len) + len
}

/// The number of bytes of a variable byte integer.
fn var_int_len(value: usize) -> usize {
    match value {
        0..128 => 1,
        128..16_384 => 2,
        16_384..2_097_152 => 3,
        _ => 4,
    }
}
