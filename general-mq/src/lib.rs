//! General purposed interfaces for message queues. Now we provide the following implementations:
//!
//! - AMQP 0-9-1
//! - MQTT 5
//!
//! By using these classes, you can configure queues with the following properties:
//!
//! - Unicast or broadcast.
//! - Reliable or best-effort.
//!
//! **Notes**
//!
//! - MQTT uses **shared queues** to implement unicast.
//! - AMQP uses **confirm channels** to implement reliable publish, and MQTT uses **QoS 1** to
//!   implement reliable publish/subscribe.
//! - The reliable `send_msg()` waits for the AMQP publisher confirm or the MQTT PUBACK. Unicast
//!   messages that cannot be routed to a receiver return an error.
//! - Receivers **MUST** call `ack()` or `nack()` for every message. The broker stops sending
//!   messages after reaching the AMQP `prefetch` or the MQTT `receive_maximum` of unacknowledged
//!   messages.
//!
//! # Relationships of Connections and Queues
//!
//! The term **connection** describes a TCP/TLS connection to the message broker.
//! The term **queue** describes a message queue or a topic within a connection.
//! You can use one connection to manage multiple queues, or one connection to manage one queue.
//!
//! A queue can only be a receiver or a sender at a time.
//!
//! ### Connections for sender/receiver queues with the same name
//!
//! The sender and the receiver are usually different programs, there are two connections to hold
//! two queues.
//!
//! For the special case that a program acts both the sender and the receiver using the same queue:
//!
//! - The AMQP implementation uses one **Channel** for one queue, so the program can manages all
//!   queues with one connection.
//! - The MQTT implementation **MUST** uses one connection for one queue, or both sender and
//!   receiver will receive packets.
//!
//! # Test
//!
//! Please prepare a [RabbitMQ](https://www.rabbitmq.com/) broker and a [EMQX](https://emqx.io/)
//! broker at **localhost** for testing.
//!
//! - To install using Docker:
//!
//!   ```sh
//!   $ docker run --rm --name rabbitmq -d -p 5672:5672 rabbitmq:management-alpine
//!   $ docker run --rm --name emqx -d -p 1883:1883 emqx/emqx
//!   ```
//!
//! Then run the test:
//!
//! ```sh
//! $ cargo test --test integration_test -- --nocapture
//! ```
//!
//! # Example
//!
//! Run RabbitMQ and then run AMQP example:
//!
//! ```sh
//! $ cargo run --example simple
//! ```
//!
//! Run EMQX and then run MQTT example:
//!
//! ```sh
//! $ RUN_MQTT= cargo run --example simple
//! ```

use std::{error::Error as StdError, fmt, sync::Arc, time::Duration};

use async_trait::async_trait;
use rand::{RngExt, distr::Alphanumeric};
use tokio::sync::{broadcast, watch};

pub mod connection;
pub mod queue;

mod amqp;
mod mqtt;

pub use amqp::{AmqpConnection, AmqpConnectionOptions, AmqpQueue, AmqpQueueOptions};
pub use mqtt::{MqttConnection, MqttConnectionOptions, MqttQueue, MqttQueueOptions};
use queue::{EventHandler, GmqQueue, MessageHandler, Status};

/// general-mq error.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Error {
    /// The confirm of a reliable queue is not received in time. The message may have been delivered.
    ConfirmTimeout,
    /// The connection or the queue is not connected in time.
    ConnectTimeout,
    /// The connection or the channel is closed before receiving the confirm of a reliable queue.
    /// The message may have been delivered.
    ConnectionLost,
    /// The broker rejected the message of a reliable queue.
    Nacked,
    /// The queue does not have [`MessageHandler`].
    NoMsgHandler,
    /// The connection is not connected or the queue (topic) is not
    /// connected (declared/subscribed).
    NotConnected,
    /// The queue is a receiver that cannot send messages.
    QueueIsReceiver,
    /// No receiver can receive the message of a reliable unicast queue.
    Unroutable,
    /// The message exceeds the maximum packet size of the connection (MQTT only).
    PacketTooLarge,
}

#[derive(Clone)]
pub enum Queue {
    Amqp(AmqpQueue),
    Mqtt(MqttQueue),
}

#[derive(Clone)]
pub enum QueueOptions<'a> {
    Amqp(AmqpQueueOptions, &'a AmqpConnection),
    Mqtt(MqttQueueOptions, &'a MqttConnection),
}

/// The status that notifies the receivers when it changes.
pub(crate) struct StatusCell<T> {
    /// The sender of the status.
    tx: Arc<watch::Sender<T>>,
}

/// The error that is shared by the error receivers and the event handler.
#[derive(Debug)]
pub(crate) struct SharedError(pub(crate) Arc<dyn StdError + Send + Sync>);

/// Identifier length of inner handlers.
pub(crate) const ID_SIZE: usize = 24;
/// Capacity of the error broadcast channel.
pub(crate) const ERROR_CAPACITY: usize = 16;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            Error::ConfirmTimeout => write!(f, "confirm timeout"),
            Error::ConnectTimeout => write!(f, "connect timeout"),
            Error::ConnectionLost => write!(f, "connection lost"),
            Error::Nacked => write!(f, "message nacked"),
            Error::NoMsgHandler => write!(f, "no message handler"),
            Error::NotConnected => write!(f, "not connected"),
            Error::QueueIsReceiver => write!(f, "this queue is a receiver"),
            Error::Unroutable => write!(f, "message unroutable"),
            Error::PacketTooLarge => write!(f, "packet too large"),
        }
    }
}

impl StdError for Error {}

impl Queue {
    pub fn new(opts: QueueOptions) -> Result<Self, String> {
        match opts {
            QueueOptions::Amqp(opts, conn) => Ok(Queue::Amqp(AmqpQueue::new(opts, conn)?)),
            QueueOptions::Mqtt(opts, conn) => Ok(Queue::Mqtt(MqttQueue::new(opts, conn)?)),
        }
    }

    /// To check if the message can be sent without exceeding the size limit. This can be used
    /// before spawning a task to send the message.
    pub fn check_msg_size(
        &self,
        payload_len: usize,
        content_type: Option<&str>,
    ) -> Result<(), Error> {
        match self {
            Queue::Amqp(q) => q.check_msg_size(payload_len, content_type),
            Queue::Mqtt(q) => q.check_msg_size(payload_len, content_type),
        }
    }
}

#[async_trait]
impl GmqQueue for Queue {
    fn name(&self) -> &str {
        match self {
            Queue::Amqp(q) => q.name(),
            Queue::Mqtt(q) => q.name(),
        }
    }

    fn is_recv(&self) -> bool {
        match self {
            Queue::Amqp(q) => q.is_recv(),
            Queue::Mqtt(q) => q.is_recv(),
        }
    }

    fn status(&self) -> Status {
        match self {
            Queue::Amqp(q) => q.status(),
            Queue::Mqtt(q) => q.status(),
        }
    }

    fn status_watch(&self) -> watch::Receiver<Status> {
        match self {
            Queue::Amqp(q) => q.status_watch(),
            Queue::Mqtt(q) => q.status_watch(),
        }
    }

    fn subscribe_errors(&self) -> broadcast::Receiver<Arc<dyn StdError + Send + Sync>> {
        match self {
            Queue::Amqp(q) => q.subscribe_errors(),
            Queue::Mqtt(q) => q.subscribe_errors(),
        }
    }

    fn set_handler(&mut self, handler: Arc<dyn EventHandler>) {
        match self {
            Queue::Amqp(q) => q.set_handler(handler),
            Queue::Mqtt(q) => q.set_handler(handler),
        }
    }

    fn clear_handler(&mut self) {
        match self {
            Queue::Amqp(q) => q.clear_handler(),
            Queue::Mqtt(q) => q.clear_handler(),
        }
    }

    fn set_msg_handler(&mut self, handler: Arc<dyn MessageHandler>) {
        match self {
            Queue::Amqp(q) => q.set_msg_handler(handler),
            Queue::Mqtt(q) => q.set_msg_handler(handler),
        }
    }

    fn connect(&mut self) -> Result<(), Box<dyn StdError>> {
        match self {
            Queue::Amqp(q) => q.connect(),
            Queue::Mqtt(q) => q.connect(),
        }
    }

    async fn close(&mut self) -> Result<(), Box<dyn StdError + Send + Sync>> {
        match self {
            Queue::Amqp(q) => q.close().await,
            Queue::Mqtt(q) => q.close().await,
        }
    }

    async fn send_msg(
        &self,
        payload: Vec<u8>,
        content_type: Option<&str>,
    ) -> Result<(), Box<dyn StdError + Send + Sync>> {
        match self {
            Queue::Amqp(q) => q.send_msg(payload, content_type).await,
            Queue::Mqtt(q) => q.send_msg(payload, content_type).await,
        }
    }
}

impl fmt::Display for SharedError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl StdError for SharedError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(self.0.as_ref())
    }
}

impl<T> Clone for StatusCell<T> {
    fn clone(&self) -> Self {
        StatusCell {
            tx: self.tx.clone(),
        }
    }
}

impl<T: Copy + PartialEq> StatusCell<T> {
    /// To create a status.
    pub(crate) fn new(status: T) -> Self {
        StatusCell {
            tx: Arc::new(watch::channel(status).0),
        }
    }

    /// To get the status.
    pub(crate) fn get(&self) -> T {
        *self.tx.borrow()
    }

    /// To set the status.
    pub(crate) fn set(&self, status: T) {
        self.tx
            .send_if_modified(|current| match *current == status {
                false => {
                    *current = status;
                    true
                }
                true => false,
            });
    }

    /// To set the status if `cond` returns `true` for the current status. Returns the result of
    /// `cond`.
    pub(crate) fn set_if(&self, status: T, cond: impl FnOnce(T) -> bool) -> bool {
        let mut applied = false;
        self.tx.send_if_modified(|current| {
            if !cond(*current) {
                return false;
            }
            applied = true;
            match *current == status {
                false => {
                    *current = status;
                    true
                }
                true => false,
            }
        });
        applied
    }

    /// To get a receiver of the status.
    pub(crate) fn subscribe(&self) -> watch::Receiver<T> {
        self.tx.subscribe()
    }
}

/// To wait for the connected status, the first error or the timeout.
pub(crate) async fn wait_connected<T: PartialEq>(
    mut status: watch::Receiver<T>,
    connected: T,
    mut errors: broadcast::Receiver<Arc<dyn StdError + Send + Sync>>,
    timeout: Duration,
) -> Result<(), Arc<dyn StdError + Send + Sync>> {
    let wait_error = async {
        loop {
            match errors.recv().await {
                Ok(e) => return e,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
            }
        }
    };
    let wait = async {
        tokio::select! {
            result = status.wait_for(|s| *s == connected) => match result {
                Err(_) => Err(Arc::new(Error::NotConnected) as Arc<dyn StdError + Send + Sync>),
                Ok(_) => Ok(()),
            },
            e = wait_error => Err(e),
        }
    };
    match tokio::time::timeout(timeout, wait).await {
        Err(_) => Err(Arc::new(Error::ConnectTimeout)),
        Ok(result) => result,
    }
}

/// Generate random alphanumeric with the specified length.
pub fn randomstring(len: usize) -> String {
    let mut rng = rand::rng();
    std::iter::repeat(())
        .map(|()| rng.sample(Alphanumeric))
        .map(char::from)
        .take(len)
        .collect()
}
