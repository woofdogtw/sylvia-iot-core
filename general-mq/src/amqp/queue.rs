use std::{
    collections::BTreeMap,
    error::Error as StdError,
    sync::{Arc, Mutex},
    time::Duration,
};

use amqprs::{
    Ack, BasicProperties, Cancel, CloseChannel, Deliver, FieldName, FieldTable, FieldValue, Nack,
    Return,
    callbacks::ChannelCallback,
    channel::{
        BasicAckArguments, BasicConsumeArguments, BasicNackArguments, BasicPublishArguments,
        BasicQosArguments, Channel, ConfirmSelectArguments, ExchangeDeclareArguments, ExchangeType,
        QueueBindArguments, QueueDeclareArguments,
    },
    consumer::AsyncConsumer,
    error::Error as AmqprsError,
};
use async_trait::async_trait;
use tokio::{
    sync::{Mutex as AsyncMutex, Notify, broadcast, oneshot, watch},
    task::{self, JoinHandle},
    time,
};

use super::connection::AmqpConnection;
use crate::{
    ERROR_CAPACITY, Error, SharedError, StatusCell,
    connection::{GmqConnection, Status as ConnStatus},
    queue::{
        EventHandler, GmqQueue, Message, MessageHandler, MsgProps, QUEUE_NAME_PATTERN, Status,
        name_validate,
    },
};

/// Manages an AMQP queue.
#[derive(Clone)]
pub struct AmqpQueue {
    /// Options of the queue.
    opts: Arc<AmqpQueueOptions>,
    /// The associated [`crate::AmqpConnection`].
    conn: Arc<AmqpConnection>,
    /// Hold the channel instance.
    channel: Arc<Mutex<Option<Channel>>>,
    /// Hold the publisher confirms of the channel for a reliable sender.
    confirms: Arc<Mutex<Option<Arc<Confirms>>>>,
    /// Notified when the broker closes the channel.
    channel_closed: Arc<Mutex<Option<Arc<Notify>>>>,
    /// Queue status.
    status: StatusCell<Status>,
    /// The sender of queue errors.
    errors: broadcast::Sender<Arc<dyn StdError + Send + Sync>>,
    /// The event handler.
    handler: Arc<Mutex<Option<Arc<dyn EventHandler>>>>,
    /// The message handler.
    msg_handler: Arc<Mutex<Option<Arc<dyn MessageHandler>>>>,
    /// The event loop to manage and monitor the channel instance.
    ev_loop: Arc<Mutex<Option<JoinHandle<()>>>>,
}

/// The queue options.
#[derive(Clone)]
#[non_exhaustive]
pub struct AmqpQueueOptions {
    /// The queue name that is used to map a AMQP queue (unicast) or an exchange (broadcast).
    ///
    /// The pattern is [`QUEUE_NAME_PATTERN`].
    pub name: String,
    /// `true` for the receiver and `false` for the sender.
    pub is_recv: bool,
    /// Reliable by selecting the confirm channel (for publish). `send_msg()` waits for the
    /// publisher confirm.
    pub reliable: bool,
    /// `true` for broadcast and `false` for unicast.
    pub broadcast: bool,
    /// Time in milliseconds from disconnection to reconnection.
    ///
    /// Default or zero value is `1000`.
    pub reconnect_millis: u64,
    /// The QoS of the receiver queue.
    ///
    /// **Note**: this value **MUST** be a positive value.
    pub prefetch: u16,
    /// Use persistent delivery mode.
    pub persistent: bool,
    /// Time in milliseconds to wait for the publisher confirm of a reliable sender.
    ///
    /// Default or zero value is `10000`.
    pub confirm_timeout_millis: u64,
}

/// The AMQP [`Message`] implementation.
struct AmqpMessage {
    /// Hold the consumer callback channel to operate ack/nack.
    channel: Channel,
    /// Hold the consumer callback deliver to operate ack/nack.
    delivery_tag: u64,
    /// Hold the consumer callback content.
    content: Vec<u8>,
    /// The content type of the message.
    content_type: Option<String>,
    /// The headers of the message except the internal sequence header.
    headers: Vec<(String, String)>,
}

/// The [`amqprs::consumer::AsyncConsumer`] implementation.
struct Consumer {
    /// The associated [`AmqpQueue`].
    queue: Arc<AmqpQueue>,
}

/// Publisher confirms of a channel.
struct Confirms {
    /// The delivery tag of the next message. Lock it while publishing to keep the tag order.
    next_tag: AsyncMutex<u64>,
    /// The pending confirms by delivery tags. `None` after the channel is closed.
    pending: Mutex<Option<BTreeMap<u64, PendingConfirm>>>,
}

/// A pending publisher confirm.
struct PendingConfirm {
    /// To send the confirm result.
    sender: oneshot::Sender<Result<(), Error>>,
    /// The message is returned as unroutable.
    returned: bool,
}

/// The [`amqprs::callbacks::ChannelCallback`] implementation for channel events and publisher
/// confirms.
struct QueueChannelCallback {
    /// The publisher confirms of the channel for a reliable sender.
    confirms: Option<Arc<Confirms>>,
    /// Notified when the broker closes the channel.
    closed: Arc<Notify>,
}

/// Default reconnect time in milliseconds.
const DEF_RECONN_TIME_MS: u64 = 1000;
/// Default publisher confirm timeout in milliseconds.
const DEF_CONFIRM_TIMEOUT_MS: u64 = 10000;
/// The header name of the delivery tag to map returned messages.
const SEQ_HEADER: &'static str = "gmq-seq";

impl AmqpQueue {
    /// Create a queue instance.
    pub fn new(opts: AmqpQueueOptions, conn: &AmqpConnection) -> Result<AmqpQueue, String> {
        let name = opts.name.as_str();
        if name.len() == 0 {
            return Err("queue name cannot be empty".to_string());
        } else if !name_validate(name) {
            return Err(format!(
                "queue name {} is not match {}",
                name, QUEUE_NAME_PATTERN
            ));
        } else if opts.is_recv && opts.prefetch == 0 {
            return Err("prefetch cannot be zero for a receiver".to_string());
        }
        let mut opts = opts;
        if opts.reconnect_millis == 0 {
            opts.reconnect_millis = DEF_RECONN_TIME_MS;
        }
        if opts.confirm_timeout_millis == 0 {
            opts.confirm_timeout_millis = DEF_CONFIRM_TIMEOUT_MS;
        }

        Ok(AmqpQueue {
            opts: Arc::new(opts),
            conn: Arc::new(conn.clone()),
            channel: Arc::new(Mutex::new(None)),
            confirms: Arc::new(Mutex::new(None)),
            channel_closed: Arc::new(Mutex::new(None)),
            status: StatusCell::new(Status::Closed),
            errors: broadcast::channel(ERROR_CAPACITY).0,
            handler: Arc::new(Mutex::new(None)),
            msg_handler: Arc::new(Mutex::new(None)),
            ev_loop: Arc::new(Mutex::new(None)),
        })
    }

    /// To check if the message can be sent. AMQP has no message size limit in the client side, so
    /// this always returns `Ok`.
    pub fn check_msg_size(&self, _payload_len: usize, _props: &MsgProps) -> Result<(), Error> {
        Ok(())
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
}

#[async_trait]
impl GmqQueue for AmqpQueue {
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

        let channel = { self.channel.lock().unwrap().take() };
        let _ = self.channel_closed.lock().unwrap().take();
        if let Some(confirms) = { self.confirms.lock().unwrap().take() } {
            confirms.close();
        }

        let mut result: Result<(), AmqprsError> = Ok(());
        if let Some(channel) = channel {
            result = channel.close().await;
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

        let (channel, confirms) = {
            let channel = match self.channel.lock().unwrap().as_ref() {
                Some(channel) if channel.is_open() => channel.clone(),
                _ => return Err(Box::new(Error::NotConnected)),
            };
            (channel, self.confirms.lock().unwrap().clone())
        };

        let mut prop = BasicProperties::default();
        if self.opts.persistent {
            prop.with_persistence(true);
        }
        if let Some(content_type) = props.content_type.as_ref() {
            prop.with_content_type(content_type);
        }
        // Header names longer than 255 bytes cannot be AMQP short strings and are ignored.
        let mut headers = FieldTable::new();
        for (name, value) in props.headers.iter() {
            if let Ok(name) = FieldName::try_from(name.as_str()) {
                headers.insert(name, FieldValue::from(value.as_str()));
            }
        }
        if headers.as_ref().len() > 0 {
            prop.with_headers(headers.clone());
        }
        // Broadcast messages without subscribers are not errors, so only unicast is mandatory.
        let mandatory = self.opts.reliable && !self.opts.broadcast;
        let mut args = BasicPublishArguments {
            mandatory,
            ..Default::default()
        };
        if self.opts.broadcast {
            args.exchange(self.opts.name.clone());
        } else {
            args.routing_key(self.opts.name.clone());
        }

        if !self.opts.reliable {
            channel.basic_publish(prop, payload, args).await?;
            return Ok(());
        }
        let confirms = match confirms {
            None => return Err(Box::new(Error::NotConnected)),
            Some(confirms) => confirms,
        };

        // Publish in a task so that cancelling this future does not break the delivery tag order.
        let (sender, receiver) = oneshot::channel();
        task::spawn(async move {
            let mut next_tag = confirms.next_tag.lock().await;
            let tag = *next_tag;
            if mandatory {
                let mut headers = headers;
                headers.insert(seq_header(), FieldValue::from(tag.to_string()));
                prop.with_headers(headers);
            }
            if !confirms.add(tag, sender) {
                return Err(Box::new(Error::NotConnected) as Box<dyn StdError + Send + Sync>);
            }
            if let Err(e) = channel.basic_publish(prop, payload, args).await {
                confirms.remove(tag);
                return Err(Box::new(e));
            }
            *next_tag += 1;
            Ok(())
        })
        .await??;

        let timeout = Duration::from_millis(self.opts.confirm_timeout_millis);
        match time::timeout(timeout, receiver).await {
            Err(_) => Err(Box::new(Error::ConfirmTimeout)),
            Ok(Err(_)) => Err(Box::new(Error::ConnectionLost)),
            Ok(Ok(result)) => Ok(result?),
        }
    }
}

impl AmqpQueueOptions {
    /// Create options with the queue name.
    pub fn new(name: impl Into<String>) -> Self {
        AmqpQueueOptions {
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

    /// Set the QoS of the receiver queue.
    pub fn prefetch(mut self, value: u16) -> Self {
        self.prefetch = value;
        self
    }

    /// Set the persistent delivery mode.
    pub fn persistent(mut self, value: bool) -> Self {
        self.persistent = value;
        self
    }

    /// Set the time in milliseconds to wait for the publisher confirm of a reliable sender.
    pub fn confirm_timeout_millis(mut self, value: u64) -> Self {
        self.confirm_timeout_millis = value;
        self
    }
}

impl Default for AmqpQueueOptions {
    fn default() -> Self {
        AmqpQueueOptions {
            name: "".to_string(),
            is_recv: false,
            reliable: false,
            broadcast: false,
            reconnect_millis: DEF_RECONN_TIME_MS,
            prefetch: 1,
            persistent: false,
            confirm_timeout_millis: DEF_CONFIRM_TIMEOUT_MS,
        }
    }
}

#[async_trait]
impl Message for AmqpMessage {
    fn payload(&self) -> &[u8] {
        &self.content
    }

    fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    fn headers(&self) -> Vec<(&str, &str)> {
        self.headers
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    async fn ack(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let args = BasicAckArguments {
            delivery_tag: self.delivery_tag,
            ..Default::default()
        };
        self.channel.basic_ack(args).await?;
        Ok(())
    }

    async fn nack(&self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        let args = BasicNackArguments {
            delivery_tag: self.delivery_tag,
            requeue: true,
            ..Default::default()
        };
        self.channel.basic_nack(args).await?;
        Ok(())
    }
}

#[async_trait]
impl AsyncConsumer for Consumer {
    async fn consume(
        &mut self,
        channel: &Channel,
        deliver: Deliver,
        basic_properties: BasicProperties,
        content: Vec<u8>,
    ) {
        let queue = self.queue.clone();
        let handler = {
            match self.queue.msg_handler().as_ref() {
                None => return (),
                Some(handler) => handler.clone(),
            }
        };
        let message = Box::new(AmqpMessage {
            channel: channel.clone(),
            delivery_tag: deliver.delivery_tag(),
            content,
            content_type: basic_properties.content_type().cloned(),
            headers: get_headers(&basic_properties),
        });

        task::spawn(async move {
            handler.on_message(queue, message).await;
        });
    }
}

impl Confirms {
    /// To create an empty instance.
    fn new() -> Self {
        Confirms {
            next_tag: AsyncMutex::new(1),
            pending: Mutex::new(Some(BTreeMap::new())),
        }
    }

    /// To add a pending confirm. Returns `false` if the channel is closed.
    fn add(&self, tag: u64, sender: oneshot::Sender<Result<(), Error>>) -> bool {
        let confirm = PendingConfirm {
            sender,
            returned: false,
        };
        match self.pending.lock().unwrap().as_mut() {
            None => false,
            Some(pending) => {
                pending.insert(tag, confirm);
                true
            }
        }
    }

    /// To remove a pending confirm.
    fn remove(&self, tag: u64) {
        if let Some(pending) = self.pending.lock().unwrap().as_mut() {
            pending.remove(&tag);
        }
    }

    /// To mark a pending confirm as returned.
    fn set_returned(&self, tag: u64) {
        let mut pending = self.pending.lock().unwrap();
        if let Some(confirm) = pending.as_mut().and_then(|pending| pending.get_mut(&tag)) {
            confirm.returned = true;
        }
    }

    /// To resolve the pending confirm of the tag, or all confirms up to the tag with `multiple`.
    fn resolve(&self, tag: u64, multiple: bool, nacked: bool) {
        let confirms: Vec<PendingConfirm> = {
            let mut pending = self.pending.lock().unwrap();
            let pending = match pending.as_mut() {
                None => return,
                Some(pending) => pending,
            };
            match multiple {
                false => pending.remove(&tag).into_iter().collect(),
                true => {
                    let rest = pending.split_off(&(tag + 1));
                    std::mem::replace(pending, rest).into_values().collect()
                }
            }
        };
        for confirm in confirms {
            let result = match (nacked, confirm.returned) {
                (true, _) => Err(Error::Nacked),
                (false, true) => Err(Error::Unroutable),
                (false, false) => Ok(()),
            };
            let _ = confirm.sender.send(result);
        }
    }

    /// To drop all pending confirms and reject new ones. The waiting senders get
    /// [`Error::ConnectionLost`].
    fn close(&self) {
        let _ = self.pending.lock().unwrap().take();
    }
}

#[async_trait]
impl ChannelCallback for QueueChannelCallback {
    async fn close(&mut self, _channel: &Channel, _close: CloseChannel) -> Result<(), AmqprsError> {
        if let Some(confirms) = self.confirms.as_ref() {
            confirms.close();
        }
        self.closed.notify_one();
        Ok(())
    }

    async fn cancel(&mut self, _channel: &Channel, _cancel: Cancel) -> Result<(), AmqprsError> {
        Ok(())
    }

    async fn flow(&mut self, _channel: &Channel, active: bool) -> Result<bool, AmqprsError> {
        Ok(active)
    }

    async fn publish_ack(&mut self, _channel: &Channel, ack: Ack) {
        if let Some(confirms) = self.confirms.as_ref() {
            confirms.resolve(ack.delivery_tag(), ack.mutiple(), false);
        }
    }

    async fn publish_nack(&mut self, _channel: &Channel, nack: Nack) {
        if let Some(confirms) = self.confirms.as_ref() {
            confirms.resolve(nack.delivery_tag(), nack.multiple(), true);
        }
    }

    async fn publish_return(
        &mut self,
        _channel: &Channel,
        _ret: Return,
        basic_properties: BasicProperties,
        _content: Vec<u8>,
    ) {
        let tag = basic_properties
            .headers()
            .and_then(|headers| headers.get(&seq_header()))
            .and_then(|value| String::try_from(value.clone()).ok())
            .and_then(|value| value.parse::<u64>().ok());
        if let (Some(tag), Some(confirms)) = (tag, self.confirms.as_ref()) {
            confirms.set_returned(tag);
        }
    }
}

/// To create an event loop runtime task.
fn create_event_loop(queue: &AmqpQueue) -> JoinHandle<()> {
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

                    let raw_conn = this.conn.get_raw_connection();
                    let channel = if let Some(raw_conn) = raw_conn {
                        match raw_conn.open_channel(None).await {
                            Err(e) => {
                                this.on_error(Box::new(e));
                                time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                    .await;
                                continue;
                            }
                            Ok(channel) => channel,
                        }
                    } else {
                        time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                        continue;
                    };
                    let confirms = match this.opts.reliable && !this.opts.is_recv {
                        false => None,
                        true => Some(Arc::new(Confirms::new())),
                    };
                    let closed = Arc::new(Notify::new());
                    let callback = QueueChannelCallback {
                        confirms: confirms.clone(),
                        closed: closed.clone(),
                    };
                    if let Err(e) = channel.register_callback(callback).await {
                        this.on_error(Box::new(e));
                        time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                        continue;
                    }
                    if this.opts.reliable {
                        let args = ConfirmSelectArguments::default();
                        if let Err(e) = channel.confirm_select(args).await {
                            this.on_error(Box::new(e));
                            time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                            continue;
                        }
                    }

                    let name = this.opts.name.as_str();
                    if this.opts.broadcast {
                        let args = ExchangeDeclareArguments::of_type(name, ExchangeType::Fanout);
                        if let Err(e) = channel.exchange_declare(args).await {
                            this.on_error(Box::new(e));
                            time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                            continue;
                        }

                        if this.opts.is_recv {
                            let mut args = QueueDeclareArguments::default();
                            args.exclusive(true);
                            let queue_name = match channel.queue_declare(args).await {
                                Err(e) => {
                                    this.on_error(Box::new(e));
                                    time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                        .await;
                                    continue;
                                }
                                Ok(Some((queue_name, _, _))) => queue_name,
                                _ => {
                                    this.on_error(Box::new(AmqprsError::ChannelUseError(
                                        "unknown queue_declare error".to_string(),
                                    )));
                                    time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                        .await;
                                    continue;
                                }
                            };

                            let args = QueueBindArguments {
                                queue: queue_name.clone(),
                                exchange: name.to_string(),
                                routing_key: "".to_string(),
                                ..Default::default()
                            };
                            if let Err(e) = channel.queue_bind(args).await {
                                this.on_error(Box::new(e));
                                time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                    .await;
                                continue;
                            }

                            let args = BasicQosArguments {
                                prefetch_count: this.opts.prefetch,
                                ..Default::default()
                            };
                            if let Err(e) = channel.basic_qos(args).await {
                                this.on_error(Box::new(e));
                                time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                    .await;
                                continue;
                            }

                            let args = BasicConsumeArguments::new(&queue_name, "");
                            let consumer = Consumer {
                                queue: this.clone(),
                            };
                            if let Err(e) = channel.basic_consume(consumer, args).await {
                                this.on_error(Box::new(e));
                                time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                    .await;
                                continue;
                            }
                        }
                    } else {
                        let mut args = QueueDeclareArguments::new(name);
                        args.durable(true);
                        if let Err(e) = channel.queue_declare(args).await {
                            this.on_error(Box::new(e));
                            time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                            continue;
                        }

                        if this.opts.is_recv {
                            let args = BasicQosArguments {
                                prefetch_count: this.opts.prefetch,
                                ..Default::default()
                            };
                            if let Err(e) = channel.basic_qos(args).await {
                                this.on_error(Box::new(e));
                                time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                    .await;
                                continue;
                            }

                            let args = BasicConsumeArguments::new(name, "");
                            let consumer = Consumer {
                                queue: this.clone(),
                            };
                            if let Err(e) = channel.basic_consume(consumer, args).await {
                                this.on_error(Box::new(e));
                                time::sleep(Duration::from_millis(this.opts.reconnect_millis))
                                    .await;
                                continue;
                            }
                        }
                    }

                    {
                        *this.confirms.lock().unwrap() = confirms;
                        *this.channel_closed.lock().unwrap() = Some(closed);
                        *this.channel.lock().unwrap() = Some(channel);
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
                    // Wait for the connection status change or the closing of the channel. The
                    // timer covers the closing that happens before waiting.
                    let closed = { this.channel_closed.lock().unwrap().clone() };
                    let mut conn_status = this.conn.status_watch();
                    tokio::select! {
                        _ = conn_status.wait_for(|s| *s != ConnStatus::Connected) => {}
                        _ = async {
                            match closed {
                                None => std::future::pending().await,
                                Some(closed) => closed.notified().await,
                            }
                        } => {}
                        _ = time::sleep(Duration::from_millis(this.opts.reconnect_millis)) => {}
                    }
                    let mut to_disconnected = true;
                    if this.conn_status() == ConnStatus::Connected {
                        if let Some(channel) = (*this.channel.lock().unwrap()).as_ref() {
                            if channel.is_open() {
                                to_disconnected = false;
                            }
                        }
                    }
                    if to_disconnected {
                        to_disconnected_fn(this.clone()).await;
                    }
                }
                Status::Disconnected => {
                    this.status.set(Status::Connecting);
                }
            }
        }
    })
}

/// The utilization function for handling disconnected.
async fn to_disconnected_fn(queue: Arc<AmqpQueue>) {
    if !queue.status.set_if(Status::Disconnected, |s| {
        s != Status::Closing && s != Status::Closed
    }) {
        return;
    }
    queue.channel.lock().unwrap().take();
    let _ = queue.channel_closed.lock().unwrap().take();
    if let Some(confirms) = queue.confirms.lock().unwrap().take() {
        confirms.close();
    }

    let handler = { (*queue.handler.lock().unwrap()).clone() };
    if let Some(handler) = handler {
        let q = queue.clone();
        task::spawn(async move {
            handler.on_status(q, Status::Disconnected).await;
        });
    }
    time::sleep(Duration::from_millis(queue.opts.reconnect_millis)).await;
    if !queue.status.set_if(Status::Connecting, |s| {
        s != Status::Closing && s != Status::Closed
    }) {
        return;
    }

    let handler = { (*queue.handler.lock().unwrap()).clone() };
    if let Some(handler) = handler {
        let q = queue.clone();
        task::spawn(async move {
            handler.on_status(q, Status::Connecting).await;
        });
    }
}

/// To get the header name of the delivery tag.
fn seq_header() -> FieldName {
    FieldName::try_from(SEQ_HEADER).unwrap()
}

/// To get the string headers except the internal sequence header.
fn get_headers(props: &BasicProperties) -> Vec<(String, String)> {
    let headers = match props.headers() {
        None => return vec![],
        Some(headers) => headers,
    };
    headers
        .as_ref()
        .iter()
        .filter(|(name, _)| name.as_ref().as_str() != SEQ_HEADER)
        .filter_map(|(name, value)| match String::try_from(value.clone()) {
            Err(_) => None,
            Ok(value) => Some((name.as_ref().clone(), value)),
        })
        .collect()
}
