use std::{
    error::Error as StdError,
    str,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use laboratory::{SpecContext, expect};
use reqwest::{Method, StatusCode, header};
use serde::Deserialize;
use tokio::{task, time};

use general_mq::{
    AmqpConnection, AmqpConnectionOptions, AmqpQueue, AmqpQueueOptions, Error, MsgProps, Queue,
    QueueOptions,
    connection::{GmqConnection, Status as ConnStatus},
    queue::{EventHandler, GmqQueue, Message, MessageHandler, Status},
};

use super::{STATE, TestState};

#[derive(Deserialize)]
struct ConnectionInfo {
    name: String,
}

#[derive(Default)]
struct Resources {
    pub conn: Vec<Box<AmqpConnection>>,
    pub queues: Vec<Box<AmqpQueue>>,
    pub mq_queues: Vec<Box<Queue>>,
}

struct TestDummyMsgHandler;

struct TestConnectHandler {
    pub recv_connected: Arc<Mutex<bool>>,
    pub recv_queue_name: Arc<Mutex<String>>,
}

struct TestRemoveHandler {
    pub connected_count: Arc<Mutex<usize>>,
}

struct TestCloseHandler {
    pub recv_closed: Arc<Mutex<bool>>,
    pub recv_queue_name: Arc<Mutex<String>>,
}

struct TestReconnectHandler {
    pub connected_count: Arc<Mutex<usize>>,
    pub recv_connecting: Arc<Mutex<bool>>,
}

struct TestErrorHandler {
    pub errors: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone)]
struct TestRecvMsgHandler {
    pub recv_messages: Arc<Mutex<Vec<Vec<u8>>>>,
    pub ack_errors: Arc<Mutex<Vec<String>>>,
    pub use_nack: Arc<Mutex<bool>>,
    pub nack_messages: Arc<Mutex<Vec<Vec<u8>>>>,
    pub nack_errors: Arc<Mutex<Vec<String>>>,
    pub recv_content_types: Arc<Mutex<Vec<Option<String>>>>,
    pub recv_headers: Arc<Mutex<Vec<Vec<(String, String)>>>>,
}

/// Queues check the connection status every `reconnect_millis` (default 1 second), so wait longer
/// than that.
const RETRY_10MS: usize = 300;

#[async_trait]
impl MessageHandler for TestDummyMsgHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, _msg: Box<dyn Message>) {}
}

#[async_trait]
impl EventHandler for TestConnectHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, queue: Arc<dyn GmqQueue>, status: Status) {
        if status == Status::Connected {
            *self.recv_connected.lock().unwrap() = true;
            *self.recv_queue_name.lock().unwrap() = queue.name().to_string();
        }
    }
}

#[async_trait]
impl EventHandler for TestErrorHandler {
    async fn on_error(&self, queue: Arc<dyn GmqQueue>, err: Box<dyn StdError + Send + Sync>) {
        let msg = format!("{}: {}", queue.name(), err);
        self.errors.lock().unwrap().push(msg);
    }

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, _status: Status) {}
}

#[async_trait]
impl EventHandler for TestRemoveHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, status: Status) {
        if status == Status::Connected {
            let mut mutex = self.connected_count.lock().unwrap();
            *mutex += 1;
        }
    }
}

#[async_trait]
impl EventHandler for TestCloseHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, queue: Arc<dyn GmqQueue>, status: Status) {
        if status == Status::Closed {
            *self.recv_closed.lock().unwrap() = true;
            *self.recv_queue_name.lock().unwrap() = queue.name().to_string();
        }
    }
}

#[async_trait]
impl EventHandler for TestReconnectHandler {
    async fn on_error(&self, _queue: Arc<dyn GmqQueue>, _err: Box<dyn StdError + Send + Sync>) {}

    async fn on_status(&self, _queue: Arc<dyn GmqQueue>, status: Status) {
        if status == Status::Connected {
            let mut mutex = self.connected_count.lock().unwrap();
            *mutex += 1;
        } else if status == Status::Connecting {
            *self.recv_connecting.lock().unwrap() = true;
        }
    }
}

#[async_trait]
impl MessageHandler for TestRecvMsgHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, msg: Box<dyn Message>) {
        let use_nack;
        {
            use_nack = *self.use_nack.lock().unwrap();
        }
        if use_nack {
            if let Err(e) = msg.nack().await {
                self.nack_errors.lock().unwrap().push(e.to_string());
            } else {
                let data = msg.payload().to_vec();
                self.nack_messages.lock().unwrap().push(data);
            }
        } else {
            if let Err(e) = msg.ack().await {
                self.ack_errors.lock().unwrap().push(e.to_string());
            } else {
                let content_type = msg.content_type().map(|v| v.to_string());
                self.recv_content_types.lock().unwrap().push(content_type);
                let mut headers: Vec<(String, String)> = msg
                    .headers()
                    .into_iter()
                    .map(|(name, value)| (name.to_string(), value.to_string()))
                    .collect();
                headers.sort();
                self.recv_headers.lock().unwrap().push(headers);
                let data = msg.payload().to_vec();
                self.recv_messages.lock().unwrap().push(data);
            }
        }
    }
}

/// Test default options.
pub fn new_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = AmqpQueueOptions::new("name".to_string())
        .reconnect_millis(0)
        .confirm_timeout_millis(0);
    let queue = AmqpQueue::new(opts, &conn);
    expect(queue.is_ok()).to_equal(true)
}

/// Test options with wrong values.
pub fn new_wrong_opts(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = AmqpQueueOptions::new("".to_string());
    let queue = AmqpQueue::new(opts, &conn);
    expect(queue.is_err()).to_equal(true)?;

    let opts = AmqpQueueOptions::new("A@".to_string());
    let queue = AmqpQueue::new(opts, &conn);
    expect(queue.is_err()).to_equal(true)?;

    let opts = AmqpQueueOptions::new("name".to_string())
        .is_recv(true)
        .prefetch(0);
    let queue = AmqpQueue::new(opts, &conn);
    expect(queue.is_err()).to_equal(true)
}

/// Test queue properties after `new()`.
pub fn properties(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = AmqpQueueOptions::new("name-send".to_string());
    let queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    if queue.name() != "name-send" {
        return Err("send name error".to_string());
    } else if queue.is_recv() {
        return Err("send queue not send".to_string());
    } else if queue.status() != Status::Closed {
        return Err("send queue status not Closed".to_string());
    }

    let opts = AmqpQueueOptions::new("name-recv".to_string()).is_recv(true);
    let queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    if queue.name() != "name-recv" {
        return Err("recv name error".to_string());
    } else if !queue.is_recv() {
        return Err("recv queue not recv".to_string());
    } else if queue.status() != Status::Closed {
        return Err("recv queue status not Closed".to_string());
    }

    Ok(())
}

/// Test `connect()` without handlers.
pub fn connect_no_handler(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = AmqpQueueOptions::new("name".to_string()).is_recv(true);
    let mut queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));
    let conn: &mut dyn GmqConnection = &mut conn;
    let queue: &mut dyn GmqQueue = &mut queue;

    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }
    queue.set_msg_handler(Arc::new(TestDummyMsgHandler {}));
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }
    state.runtime.block_on(wait_connected(queue, RETRY_10MS))
}

/// Test `connect()` with a handler.
pub fn connect_with_handler(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let handler = Arc::new(TestConnectHandler {
        recv_connected: Arc::new(Mutex::new(false)),
        recv_queue_name: Arc::new(Mutex::new("".to_string())),
    });
    create_conn_rsc(state, &mut resources, Some(handler.clone()), true)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    state.runtime.block_on(async move {
        let mut retry = RETRY_10MS;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                if *handler.recv_connected.lock().unwrap()
                    && handler.recv_queue_name.lock().unwrap().as_str() == "name"
                {
                    return Ok(());
                }
            }
            retry = retry - 1;
        }
        Err("not connected".to_string())
    })
}

/// Test `connect()` for a conneted queue.
pub fn connect_after_connect(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = AmqpQueueOptions::new("name".to_string()).is_recv(true);
    let mut queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues = vec![Box::new(queue.clone())];
    let queue: &mut dyn GmqQueue = &mut queue;

    queue.set_msg_handler(Arc::new(TestDummyMsgHandler {}));
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }
    expect(queue.connect().is_ok()).to_equal(true)
}

/// Test `connect()` before the connection is connected, to check that the queue connects by the
/// connection status instead of checking every `reconnect_millis`.
pub fn connect_reconnect(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = AmqpQueueOptions::new("name".to_string()).reconnect_millis(3000);
    let mut queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));
    let conn: &mut dyn GmqConnection = &mut conn;
    let queue: &mut dyn GmqQueue = &mut queue;

    // The queue finds the connection not connected and waits for the connection status.
    let start = Instant::now();
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }
    state
        .runtime
        .block_on(time::sleep(Duration::from_millis(100)));
    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }
    state.runtime.block_on(wait_connected(queue, 450))?;
    let elapsed = start.elapsed().as_millis();
    if elapsed >= 2950 {
        return Err(format!(
            "connected after {} ms, expect before `reconnect_millis` (3000 ms)",
            elapsed
        ));
    }
    Ok(())
}

/// Test remove the handler.
pub fn clear_handler(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let handler = Arc::new(TestRemoveHandler {
        connected_count: Arc::new(Mutex::new(0)),
    });
    create_conn_rsc(state, &mut resources, Some(handler.clone()), false)?;

    let conn = match resources.conn.get_mut(0) {
        None => return Err(format!("should have a connection")),
        Some(conn) => conn,
    };
    let queue = match resources.queues.get_mut(0) {
        None => return Err(format!("should have a queue")),
        Some(q) => q,
    };
    queue.clear_handler();

    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }

    let count = state.runtime.block_on(async move {
        let mut retry = RETRY_10MS;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            if queue.status() == Status::Connected {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err("not connected".to_string());
        }
        time::sleep(Duration::from_millis(10)).await;
        Ok(*handler.connected_count.lock().unwrap())
    })?;
    expect(count).to_equal(0 as usize)
}

/// Test `close()`.
pub fn close(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let handler = Arc::new(TestCloseHandler {
        recv_closed: Arc::new(Mutex::new(false)),
        recv_queue_name: Arc::new(Mutex::new("".to_string())),
    });
    create_conn_rsc(state, &mut resources, Some(handler.clone()), true)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let queue = match resources.queues.get_mut(0) {
        None => return Err(format!("should have a queue")),
        Some(q) => q,
    };

    state.runtime.block_on(async move {
        if let Err(e) = queue.close().await {
            return Err(format!("close() error: {}", e));
        }
        let mut retry = RETRY_10MS;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                if *handler.recv_closed.lock().unwrap()
                    && handler.recv_queue_name.lock().unwrap().as_str() == "name"
                {
                    return Ok(());
                }
            }
            retry = retry - 1;
        }
        Err("not closed".to_string())
    })
}

/// Test `close()` for a closed connection.
pub fn close_after_close(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    create_conn_rsc(state, &mut resources, None, true)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let queue = match resources.queues.get_mut(0) {
        None => return Err(format!("should have a queue")),
        Some(q) => q,
    };

    state.runtime.block_on(async move {
        if let Err(e) = queue.close().await {
            return Err(format!("close error: {}", e));
        }
        if queue.status() != Status::Closed {
            return Err("status is not Closed".to_string());
        }
        if let Err(e) = queue.close().await {
            return Err(format!("close again error: {}", e));
        }
        if queue.status() != Status::Closed {
            return Err("status is not Closed".to_string());
        }
        Ok(())
    })
}

/// Test send with an invalid queue.
pub fn send_error(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();

    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = AmqpQueueOptions::new("name".to_string()).is_recv(true);
    let mut queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() recv error: {}", e)),
        Ok(q) => q,
    };

    if let Ok(()) = queue.connect() {
        return Err("connect to recv queue without handler error".to_string());
    }

    match state
        .runtime
        .block_on(async { queue.send_msg(vec![], MsgProps::new()).await })
    {
        Err(_) => (),
        Ok(()) => return Err("send to recv queue should error".to_string()),
    }

    let opts = AmqpQueueOptions::new("name".to_string()).is_recv(false);
    let queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() send error: {}", e)),
        Ok(q) => q,
    };
    match state
        .runtime
        .block_on(async { queue.send_msg(vec![], MsgProps::new()).await })
    {
        Err(_) => (),
        Ok(()) => return Err("send to not-connected queue should error".to_string()),
    }

    Ok(())
}

/// Test declaring an exchange and a queue that conflict with existing ones.
pub fn declare_error(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    const EXCHANGE: &'static str = "conflict.exchange";
    const QUEUE: &'static str = "conflict.queue";
    state.runtime.block_on(async {
        put_rabbitmq_rsc(
            "exchanges",
            EXCHANGE,
            r#"{"type":"direct","durable":false}"#,
        )
        .await?;
        put_rabbitmq_rsc(
            "queues",
            QUEUE,
            r#"{"durable":true,"arguments":{"x-max-length":10}}"#,
        )
        .await
    })?;

    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let handler = Arc::new(TestErrorHandler {
        errors: Arc::new(Mutex::new(vec![])),
    });
    // The fanout exchange conflicts with the direct one, and the queue without arguments conflicts
    // with the one with `x-max-length`.
    let opts = [
        AmqpQueueOptions::new(EXCHANGE)
            .is_recv(true)
            .broadcast(true),
        AmqpQueueOptions::new(QUEUE).is_recv(false),
    ];
    for opts in opts {
        let mut queue = match AmqpQueue::new(opts, &conn) {
            Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
            Ok(q) => q,
        };
        queue.set_handler(handler.clone());
        queue.set_msg_handler(Arc::new(TestDummyMsgHandler {}));
        if let Err(e) = queue.connect() {
            return Err(format!("GmqQueue::connect() error: {}", e));
        }
        state.queues.push(Box::new(queue));
    }
    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }

    let result = state.runtime.block_on(async {
        for _ in 0..RETRY_10MS {
            time::sleep(Duration::from_millis(10)).await;
            let errors = handler.errors.lock().unwrap().clone();
            let exchange = errors.iter().any(|e| e.starts_with(EXCHANGE));
            let queue = errors.iter().any(|e| e.starts_with(QUEUE));
            if exchange && queue {
                return Ok(());
            }
        }
        Err(format!(
            "declare errors not received: {:?}",
            handler.errors.lock().unwrap()
        ))
    });
    for queue in state.queues.iter() {
        if queue.status() == Status::Connected {
            return Err(format!("queue {} should not be connected", queue.name()));
        }
    }
    let _ = state.runtime.block_on(async {
        delete_rabbitmq_rsc("exchanges", EXCHANGE).await?;
        delete_rabbitmq_rsc("queues", QUEUE).await
    });
    result
}

/// Test default options.
pub fn mq_new_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Amqp(
        AmqpQueueOptions::new("name".to_string()).reconnect_millis(0),
        &conn,
    );
    let queue = Queue::new(opts);
    expect(queue.is_ok()).to_equal(true)
}

/// Test options with wrong values.
pub fn mq_new_wrong_opts(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Amqp(AmqpQueueOptions::new("".to_string()), &conn);
    let queue = Queue::new(opts);
    expect(queue.is_err()).to_equal(true)?;

    let opts = QueueOptions::Amqp(AmqpQueueOptions::new("A@".to_string()), &conn);
    let queue = Queue::new(opts);
    expect(queue.is_err()).to_equal(true)?;

    let opts = QueueOptions::Amqp(
        AmqpQueueOptions::new("name".to_string())
            .is_recv(true)
            .prefetch(0),
        &conn,
    );
    let queue = Queue::new(opts);
    expect(queue.is_err()).to_equal(true)
}

/// Test queue properties after `new()`.
pub fn mq_properties(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Amqp(AmqpQueueOptions::new("name-send".to_string()), &conn);
    let queue = match Queue::new(opts) {
        Err(e) => return Err(format!("Queue::new() error: {}", e)),
        Ok(q) => q,
    };
    if queue.name() != "name-send" {
        return Err("send name error".to_string());
    } else if queue.is_recv() {
        return Err("send queue not send".to_string());
    } else if queue.status() != Status::Closed {
        return Err("send queue status not Closed".to_string());
    }

    let opts = QueueOptions::Amqp(
        AmqpQueueOptions::new("name-recv".to_string()).is_recv(true),
        &conn,
    );
    let queue = match Queue::new(opts) {
        Err(e) => return Err(format!("Queue::new() error: {}", e)),
        Ok(q) => q,
    };
    if queue.name() != "name-recv" {
        return Err("recv name error".to_string());
    } else if !queue.is_recv() {
        return Err("recv queue not recv".to_string());
    } else if queue.status() != Status::Closed {
        return Err("recv queue status not Closed".to_string());
    }

    Ok(())
}

/// Test `connect()` without handlers.
pub fn mq_connect_no_handler(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = QueueOptions::Amqp(
        AmqpQueueOptions::new("name".to_string()).is_recv(true),
        &conn,
    );
    let mut queue = match Queue::new(opts) {
        Err(e) => return Err(format!("Queue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));
    let conn: &mut dyn GmqConnection = &mut conn;
    let queue: &mut dyn GmqQueue = &mut queue;

    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }
    queue.set_msg_handler(Arc::new(TestDummyMsgHandler {}));
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }
    state.runtime.block_on(wait_connected(queue, RETRY_10MS))
}

/// Test `connect()` with a handler.
pub fn mq_connect_with_handler(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let handler = Arc::new(TestConnectHandler {
        recv_connected: Arc::new(Mutex::new(false)),
        recv_queue_name: Arc::new(Mutex::new("".to_string())),
    });
    mq_create_conn_rsc(state, &mut resources, Some(handler.clone()), true)?;

    for queue in resources.mq_queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    state.runtime.block_on(async move {
        let mut retry = RETRY_10MS;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                if *handler.recv_connected.lock().unwrap()
                    && handler.recv_queue_name.lock().unwrap().as_str() == "name"
                {
                    return Ok(());
                }
            }
            retry = retry - 1;
        }
        Err("not connected".to_string())
    })
}

/// Test `connect()` for a conneted queue.
pub fn mq_connect_after_connect(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = QueueOptions::Amqp(
        AmqpQueueOptions::new("name".to_string()).is_recv(true),
        &conn,
    );
    let mut queue = match Queue::new(opts) {
        Err(e) => return Err(format!("Queue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues = vec![Box::new(queue.clone())];
    let queue: &mut dyn GmqQueue = &mut queue;

    queue.set_msg_handler(Arc::new(TestDummyMsgHandler {}));
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }
    expect(queue.connect().is_ok()).to_equal(true)
}

/// Test remove the handler.
pub fn mq_clear_handler(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let handler = Arc::new(TestRemoveHandler {
        connected_count: Arc::new(Mutex::new(0)),
    });
    mq_create_conn_rsc(state, &mut resources, Some(handler.clone()), false)?;

    let conn = match resources.conn.get_mut(0) {
        None => return Err(format!("should have a connection")),
        Some(conn) => conn,
    };
    let queue = match resources.mq_queues.get_mut(0) {
        None => return Err(format!("should have a queue")),
        Some(q) => q,
    };
    queue.clear_handler();

    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }

    let count = state.runtime.block_on(async move {
        let mut retry = RETRY_10MS;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            if queue.status() == Status::Connected {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err("not connected".to_string());
        }
        time::sleep(Duration::from_millis(10)).await;
        Ok(*handler.connected_count.lock().unwrap())
    })?;
    expect(count).to_equal(0 as usize)
}

/// Test `close()`.
pub fn mq_close(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let handler = Arc::new(TestCloseHandler {
        recv_closed: Arc::new(Mutex::new(false)),
        recv_queue_name: Arc::new(Mutex::new("".to_string())),
    });
    mq_create_conn_rsc(state, &mut resources, Some(handler.clone()), true)?;

    for queue in resources.mq_queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let queue = match resources.mq_queues.get_mut(0) {
        None => return Err(format!("should have a queue")),
        Some(q) => q,
    };

    state.runtime.block_on(async move {
        if let Err(e) = queue.close().await {
            return Err(format!("close() error: {}", e));
        }
        let mut retry = RETRY_10MS;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                if *handler.recv_closed.lock().unwrap()
                    && handler.recv_queue_name.lock().unwrap().as_str() == "name"
                {
                    return Ok(());
                }
            }
            retry = retry - 1;
        }
        Err("not closed".to_string())
    })
}

/// Test `close()` for a closed queue.
pub fn mq_close_after_close(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    mq_create_conn_rsc(state, &mut resources, None, true)?;

    for queue in resources.mq_queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let queue = match resources.mq_queues.get_mut(0) {
        None => return Err(format!("should have a queue")),
        Some(q) => q,
    };

    state.runtime.block_on(async move {
        if let Err(e) = queue.close().await {
            return Err(format!("close error: {}", e));
        }
        if queue.status() != Status::Closed {
            return Err("status is not Closed".to_string());
        }
        if let Err(e) = queue.close().await {
            return Err(format!("close again error: {}", e));
        }
        if queue.status() != Status::Closed {
            return Err("status is not Closed".to_string());
        }
        Ok(())
    })
}

/// Test send with an invalid queue.
pub fn mq_send_error(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();

    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Amqp(
        AmqpQueueOptions::new("name".to_string()).is_recv(true),
        &conn,
    );
    let mut queue = match Queue::new(opts) {
        Err(e) => return Err(format!("Queue::new() recv error: {}", e)),
        Ok(q) => q,
    };

    if let Ok(()) = queue.connect() {
        return Err("connect to recv queue without handler error".to_string());
    }

    match state
        .runtime
        .block_on(async { queue.send_msg(vec![], MsgProps::new()).await })
    {
        Err(_) => (),
        Ok(()) => return Err("send to recv queue should error".to_string()),
    }

    let opts = QueueOptions::Amqp(
        AmqpQueueOptions::new("name".to_string()).is_recv(false),
        &conn,
    );
    let queue = match Queue::new(opts) {
        Err(e) => return Err(format!("Queue::new() send error: {}", e)),
        Ok(q) => q,
    };
    match state
        .runtime
        .block_on(async { queue.send_msg(vec![], MsgProps::new()).await })
    {
        Err(_) => (),
        Ok(()) => return Err("send to not-connected queue should error".to_string()),
    }
    expect(queue.check_msg_size(0, &MsgProps::new()).is_ok()).to_equal(true)?;

    Ok(())
}

/// Test reconnect by closing/connecting the associated connection.
pub fn reconnect(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let handler = Arc::new(TestReconnectHandler {
        connected_count: Arc::new(Mutex::new(0)),
        recv_connecting: Arc::new(Mutex::new(false)),
    });
    create_conn_rsc(state, &mut resources, Some(handler.clone()), true)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let conn = match resources.conn.get_mut(0) {
        None => return Err(format!("should have a connection")),
        Some(conn) => conn,
    };
    let queue = match resources.queues.get_mut(0) {
        None => return Err(format!("should have a queue")),
        Some(q) => q,
    };

    state.runtime.block_on(async move {
        if let Err(e) = conn.close().await {
            return Err(format!("close connection error: {}", e));
        }

        let mut retry = 200;
        let mut recv_connecting = false;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            if *handler.recv_connecting.lock().unwrap() {
                recv_connecting = true;
                break;
            }
            retry = retry - 1;
        }
        if !recv_connecting {
            return Err("no connecting event".to_string());
        }

        if let Err(e) = conn.connect() {
            return Err(format!("GmqConnection::connect() again error: {}", e));
        }
        if let Err(e) = wait_connected(queue.as_ref(), 1000).await {
            return Err(format!("wait reconnect connected error: {}", e));
        }
        Ok(())
    })
}

/// Send unicast data to one receiver.
pub fn data_unicast_1to1(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string());
    let handlers = create_msg_rsc(state, &mut resources, &opts, 1)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let send_queue = match resources.queues.get_mut(0) {
        None => return Err(format!("should have send queue")),
        Some(q) => q,
    };
    let handler = match handlers.get(0) {
        None => return Err(format!("should have a handler")),
        Some(handler) => handler,
    };

    let dataset = ["1", "2"];
    for data in dataset {
        let queue_clone = send_queue.clone();
        task::spawn(async move {
            let _ = queue_clone
                .send_msg(data.as_bytes().to_vec(), MsgProps::new())
                .await;
        });
    }

    state.runtime.block_on(async move {
        let mut len = 0;
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 2 {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("received {}/2 messages", len));
        }
        let msg1;
        let msg2;
        {
            let messages = handler.recv_messages.lock().unwrap();
            let slice = messages.as_slice();
            msg1 = get_message(slice, 0)?;
            msg2 = get_message(slice, 1)?;
        }
        if msg1 == msg2 {
            return Err("duplicate message".to_string());
        }
        Ok(())
    })
}

/// Send data with and without the content type and headers. Non-string headers from other
/// publishers are ignored.
pub fn data_content_type(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string()).reliable(true);
    let handlers = create_msg_rsc(state, &mut resources, &opts, 1)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let send_queue = match resources.queues.get(0) {
        None => return Err(format!("should have send queue")),
        Some(q) => q.clone(),
    };
    let handler = match handlers.get(0) {
        None => return Err(format!("should have a handler")),
        Some(handler) => handler.clone(),
    };

    state.runtime.block_on(async move {
        let dataset = [
            (
                "1",
                MsgProps::new()
                    .content_type(Some("application/x-protobuf"))
                    .header("k2", "v2")
                    .header("k1", "v1"),
            ),
            ("2", MsgProps::new()),
            (
                "3",
                MsgProps::new().headers(vec![("k".to_string(), "v".to_string())]),
            ),
        ];
        for (data, props) in dataset {
            if let Err(e) = send_queue.send_msg(data.as_bytes().to_vec(), props).await {
                return Err(format!("send {} error: {}", data, e));
            }
        }
        // A message with a non-string header from another publisher.
        let body = concat!(
            r#"{"properties":{"headers":{"n":1,"s":"v"}},"#,
            r#""routing_key":"name","payload":"4","payload_encoding":"string"}"#
        );
        publish_rabbitmq_msg(body).await?;
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            if handler.recv_messages.lock().unwrap().len() == 4 {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!(
                "received {}/4 messages",
                handler.recv_messages.lock().unwrap().len()
            ));
        }
        let messages = handler.recv_messages.lock().unwrap().clone();
        let content_types = handler.recv_content_types.lock().unwrap().clone();
        let headers = handler.recv_headers.lock().unwrap().clone();
        let mut received: Vec<(Vec<u8>, Option<String>, Vec<(String, String)>)> = messages
            .into_iter()
            .zip(content_types.into_iter())
            .zip(headers.into_iter())
            .map(|((data, content_type), headers)| (data, content_type, headers))
            .collect();
        received.sort();
        let header = |name: &str, value: &str| (name.to_string(), value.to_string());
        expect(received).to_equal(vec![
            (
                b"1".to_vec(),
                Some("application/x-protobuf".to_string()),
                vec![header("k1", "v1"), header("k2", "v2")],
            ),
            (b"2".to_vec(), None, vec![]),
            (b"3".to_vec(), None, vec![header("k", "v")]),
            (b"4".to_vec(), None, vec![header("s", "v")]),
        ])
    })
}

/// Send unicast data to 3 receivers.
pub fn data_unicast_1to3(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string());
    let handlers = create_msg_rsc(state, &mut resources, &opts, 3)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let send_queue = match resources.queues.get_mut(0) {
        None => return Err(format!("should have send queue")),
        Some(q) => q,
    };
    let handler1 = match handlers.get(0) {
        None => return Err(format!("should have a handler 1")),
        Some(handler) => handler,
    };
    let handler2 = match handlers.get(1) {
        None => return Err(format!("should have a handler 2")),
        Some(handler) => handler,
    };
    let handler3 = match handlers.get(2) {
        None => return Err(format!("should have a handler 3")),
        Some(handler) => handler,
    };

    let dataset = ["1", "2", "3", "4", "5", "6"];
    for data in dataset {
        let queue_clone = send_queue.clone();
        task::spawn(async move {
            let _ = queue_clone
                .send_msg(data.as_bytes().to_vec(), MsgProps::new())
                .await;
        });
    }

    state.runtime.block_on(async move {
        let mut len = 0;
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                len = handler1.recv_messages.lock().unwrap().len()
                    + handler2.recv_messages.lock().unwrap().len()
                    + handler3.recv_messages.lock().unwrap().len();
            }
            if len == 6 {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("received {}/6 messages", len));
        }
        let mut all_msg = vec![];
        {
            let messages = handler1.recv_messages.lock().unwrap();
            let messages = messages.as_slice();
            let len = messages.len();
            for i in 0..len {
                let str = get_message(messages, i)?;
                if all_msg.contains(&str) {
                    return Err("duplicate message".to_string());
                }
                all_msg.push(str);
            }
            let messages = handler2.recv_messages.lock().unwrap();
            let messages = messages.as_slice();
            let len = messages.len();
            for i in 0..len {
                let str = get_message(messages, i)?;
                if all_msg.contains(&str) {
                    return Err("duplicate message".to_string());
                }
                all_msg.push(str);
            }
            let messages = handler3.recv_messages.lock().unwrap();
            let messages = messages.as_slice();
            let len = messages.len();
            for i in 0..len {
                let str = get_message(messages, i)?;
                if all_msg.contains(&str) {
                    return Err("duplicate message".to_string());
                }
                all_msg.push(str);
            }
        }
        Ok(())
    })
}

/// Send broadcast data to one receiver.
pub fn data_broadcast_1to1(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string()).broadcast(true);
    let handlers = create_msg_rsc(state, &mut resources, &opts, 1)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let send_queue = match resources.queues.get_mut(0) {
        None => return Err(format!("should have send queue")),
        Some(q) => q,
    };
    let handler = match handlers.get(0) {
        None => return Err(format!("should have a handler")),
        Some(handler) => handler,
    };

    let dataset = ["1", "2"];
    for data in dataset {
        let queue_clone = send_queue.clone();
        task::spawn(async move {
            let _ = queue_clone
                .send_msg(data.as_bytes().to_vec(), MsgProps::new())
                .await;
        });
    }

    state.runtime.block_on(async move {
        let mut len = 0;
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 2 {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("received {}/2 messages", len));
        }
        let msg1;
        let msg2;
        {
            let messages = handler.recv_messages.lock().unwrap();
            let slice = messages.as_slice();
            msg1 = get_message(slice, 0)?;
            msg2 = get_message(slice, 1)?;
        }
        if msg1 == msg2 {
            return Err("duplicate message".to_string());
        }
        Ok(())
    })
}

/// Send broadcast data to 3 receivers.
pub fn data_broadcast_1to3(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string()).broadcast(true);
    let handlers = create_msg_rsc(state, &mut resources, &opts, 3)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let send_queue = match resources.queues.get_mut(0) {
        None => return Err(format!("should have send queue")),
        Some(q) => q,
    };
    let handler1 = match handlers.get(0) {
        None => return Err(format!("should have a handler 1")),
        Some(handler) => handler,
    };
    let handler2 = match handlers.get(1) {
        None => return Err(format!("should have a handler 2")),
        Some(handler) => handler,
    };
    let handler3 = match handlers.get(2) {
        None => return Err(format!("should have a handler 3")),
        Some(handler) => handler,
    };

    let dataset = ["1", "2"];
    for data in dataset {
        let queue_clone = send_queue.clone();
        task::spawn(async move {
            let _ = queue_clone
                .send_msg(data.as_bytes().to_vec(), MsgProps::new())
                .await;
        });
    }

    state.runtime.block_on(async move {
        let mut len1 = 0;
        let mut len2 = 0;
        let mut len3 = 0;
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                len1 = handler1.recv_messages.lock().unwrap().len();
                len2 = handler2.recv_messages.lock().unwrap().len();
                len3 = handler3.recv_messages.lock().unwrap().len();
            }
            if len1 + len2 + len3 == 6 {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("received {}/6 messages", len1 + len2 + len3));
        } else if len1 != len2 || len2 != len3 {
            return Err(format!("receive count not all 2"));
        }
        let mut msg1;
        let mut msg2;
        {
            let messages = handler1.recv_messages.lock().unwrap();
            let slice = messages.as_slice();
            msg1 = get_message(slice, 0)?;
            msg2 = get_message(slice, 1)?;
        }
        if msg1 == msg2 {
            return Err("duplicate message handler 1".to_string());
        }
        {
            let messages = handler2.recv_messages.lock().unwrap();
            let slice = messages.as_slice();
            msg1 = get_message(slice, 0)?;
            msg2 = get_message(slice, 1)?;
        }
        if msg1 == msg2 {
            return Err("duplicate message handler 2".to_string());
        }
        {
            let messages = handler3.recv_messages.lock().unwrap();
            let slice = messages.as_slice();
            msg1 = get_message(slice, 0)?;
            msg2 = get_message(slice, 1)?;
        }
        if msg1 == msg2 {
            return Err("duplicate message handler 3".to_string());
        }
        Ok(())
    })
}

/// Send reliable data by sending data to a closed queue then it will receive after connecting.
pub fn data_reliable(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string()).reliable(true);
    let handlers = create_msg_rsc(state, &mut resources, &opts, 1)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let handler = match handlers.get(0) {
        None => return Err(format!("should have a handler")),
        Some(handler) => handler,
    };

    state.runtime.block_on(async move {
        let queue = match resources.queues.get_mut(0) {
            None => return Err(format!("should have send queue")),
            Some(q) => q,
        };
        if let Err(e) = queue.send_msg(b"1".to_vec(), MsgProps::new()).await {
            return Err(format!("send 1 error: {}", e));
        }
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            let len;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 1 {
                let msg = match get_message(handler.recv_messages.lock().unwrap().as_slice(), 0) {
                    Err(e) => return Err(format!("cannot get message[0]: {}", e)),
                    Ok(s) => s,
                };
                if !msg.eq("1") {
                    return Err(format!("should receive 1, not {}", msg.as_str()));
                }
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("cannot receive 1"));
        }

        let queue = match resources.queues.get_mut(1) {
            None => return Err(format!("should have recv queue")),
            Some(q) => q,
        };
        if let Err(e) = queue.close().await {
            return Err(format!("close recv error: {}", e));
        }
        let queue = match resources.queues.get_mut(0) {
            None => return Err(format!("should have send queue - 2")),
            Some(q) => q,
        };
        if let Err(e) = queue.send_msg(b"2".to_vec(), MsgProps::new()).await {
            return Err(format!("send 2 error: {}", e));
        }
        let queue = match resources.queues.get_mut(1) {
            None => return Err(format!("should have recv queue - 2")),
            Some(q) => q,
        };
        if let Err(e) = queue.connect() {
            return Err(format!("connect recv error: {}", e));
        }
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            let len;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 2 {
                let msg = match get_message(handler.recv_messages.lock().unwrap().as_slice(), 1) {
                    Err(e) => return Err(format!("cannot get message[1]: {}", e)),
                    Ok(s) => s,
                };
                if !msg.eq("2") {
                    return Err(format!("should receive 2, not {}", msg.as_str()));
                }
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("cannot receive 2"));
        }
        Ok(())
    })
}

/// Send unreliable data by sending data to a closed queue then it SHOULD receive after connecting
/// because of AMQP.
pub fn data_best_effort(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string()).reliable(false);
    let handlers = create_msg_rsc(state, &mut resources, &opts, 1)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let handler = match handlers.get(0) {
        None => return Err(format!("should have a handler")),
        Some(handler) => handler,
    };

    state.runtime.block_on(async move {
        let queue = match resources.queues.get_mut(0) {
            None => return Err(format!("should have send queue")),
            Some(q) => q,
        };
        if let Err(e) = queue.send_msg(b"1".to_vec(), MsgProps::new()).await {
            return Err(format!("send 1 error: {}", e));
        }
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            let len;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 1 {
                let msg = match get_message(handler.recv_messages.lock().unwrap().as_slice(), 0) {
                    Err(e) => return Err(format!("cannot get message[0]: {}", e)),
                    Ok(s) => s,
                };
                if !msg.eq("1") {
                    return Err(format!("should receive 1, not {}", msg.as_str()));
                }
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("cannot receive 1"));
        }

        let queue = match resources.queues.get_mut(1) {
            None => return Err(format!("should have recv queue")),
            Some(q) => q,
        };
        if let Err(e) = queue.close().await {
            return Err(format!("close recv error: {}", e));
        }
        let queue = match resources.queues.get_mut(0) {
            None => return Err(format!("should have send queue - 2")),
            Some(q) => q,
        };
        if let Err(e) = queue.send_msg(b"2".to_vec(), MsgProps::new()).await {
            return Err(format!("send 2 error: {}", e));
        }
        let queue = match resources.queues.get_mut(1) {
            None => return Err(format!("should have recv queue - 2")),
            Some(q) => q,
        };
        if let Err(e) = queue.connect() {
            return Err(format!("connect recv error: {}", e));
        }
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            let len;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 2 {
                let msg = match get_message(handler.recv_messages.lock().unwrap().as_slice(), 1) {
                    Err(e) => return Err(format!("cannot get message[1]: {}", e)),
                    Ok(s) => s,
                };
                if !msg.eq("2") {
                    return Err(format!("should receive 2, not {}", msg.as_str()));
                }
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("cannot receive 2"));
        }
        Ok(())
    })
}

/// Send persistent data by sending data to a closed queue then it will receive after connecting.
pub fn data_persistent(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string())
        .reliable(true)
        .persistent(true);
    let handlers = create_msg_rsc(state, &mut resources, &opts, 1)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let handler = match handlers.get(0) {
        None => return Err(format!("should have a handler")),
        Some(handler) => handler,
    };

    state.runtime.block_on(async move {
        let queue = match resources.queues.get_mut(0) {
            None => return Err(format!("should have send queue")),
            Some(q) => q,
        };
        if let Err(e) = queue.send_msg(b"1".to_vec(), MsgProps::new()).await {
            return Err(format!("send 1 error: {}", e));
        }
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            let len;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 1 {
                let msg = match get_message(handler.recv_messages.lock().unwrap().as_slice(), 0) {
                    Err(e) => return Err(format!("cannot get message[0]: {}", e)),
                    Ok(s) => s,
                };
                if !msg.eq("1") {
                    return Err(format!("should receive 1, not {}", msg.as_str()));
                }
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("cannot receive 1"));
        }

        let queue = match resources.queues.get_mut(1) {
            None => return Err(format!("should have recv queue")),
            Some(q) => q,
        };
        if let Err(e) = queue.close().await {
            return Err(format!("close recv error: {}", e));
        }
        let queue = match resources.queues.get_mut(0) {
            None => return Err(format!("should have send queue - 2")),
            Some(q) => q,
        };
        if let Err(e) = queue.send_msg(b"2".to_vec(), MsgProps::new()).await {
            return Err(format!("send 2 error: {}", e));
        }
        let queue = match resources.queues.get_mut(1) {
            None => return Err(format!("should have recv queue - 2")),
            Some(q) => q,
        };
        if let Err(e) = queue.connect() {
            return Err(format!("connect recv error: {}", e));
        }
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            let len;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 2 {
                let msg = match get_message(handler.recv_messages.lock().unwrap().as_slice(), 1) {
                    Err(e) => return Err(format!("cannot get message[1]: {}", e)),
                    Ok(s) => s,
                };
                if !msg.eq("2") {
                    return Err(format!("should receive 2, not {}", msg.as_str()));
                }
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("cannot receive 2"));
        }
        Ok(())
    })
}

/// Test NACK and then the queue will receive the data again.
pub fn data_nack(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = AmqpQueueOptions::new("name".to_string()).reliable(true);
    let handlers = create_msg_rsc(state, &mut resources, &opts, 1)?;

    for queue in resources.queues.iter() {
        state
            .runtime
            .block_on(wait_connected(queue.as_ref(), RETRY_10MS))?;
    }

    let handler = match handlers.get(0) {
        None => return Err(format!("should have a handler")),
        Some(handler) => handler,
    };

    state.runtime.block_on(async move {
        {
            *handler.use_nack.lock().unwrap() = true;
        }
        let queue = match resources.queues.get_mut(0) {
            None => return Err(format!("should have send queue")),
            Some(q) => q,
        };
        if let Err(e) = queue.send_msg(b"1".to_vec(), MsgProps::new()).await {
            return Err(format!("send 1 error: {}", e));
        }
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            let len;
            {
                len = handler.nack_messages.lock().unwrap().len();
            }
            if len > 0 {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("cannot receive 1 for nack"));
        }
        {
            *handler.use_nack.lock().unwrap() = false;
        }
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            let len;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 1 {
                let msg = match get_message(handler.recv_messages.lock().unwrap().as_slice(), 0) {
                    Err(e) => return Err(format!("cannot get message[0]: {}", e)),
                    Ok(s) => s,
                };
                if !msg.eq("1") {
                    return Err(format!("should receive 1, not {}", msg.as_str()));
                }
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("cannot receive 1"));
        }
        Ok(())
    })
}

/// Test publisher confirms of a reliable unicast sender.
pub fn data_confirm(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    const QUEUE: &'static str = "confirm.queue";
    let opts = AmqpQueueOptions::new(QUEUE).reliable(true);
    let queue = create_sender_rsc(state, opts)?;

    let result = state.runtime.block_on(async {
        if let Err(e) = queue.send_msg(b"ack".to_vec(), MsgProps::new()).await {
            return Err(format!("send ack error: {}", e));
        }

        // Cancelling a sending should not break the order of delivery tags.
        let _ = time::timeout(
            Duration::ZERO,
            queue.send_msg(b"cancel".to_vec(), MsgProps::new()),
        )
        .await;

        let mut tasks = vec![];
        for i in 0..50 {
            let queue = queue.clone();
            tasks.push(task::spawn(async move {
                queue
                    .send_msg(i.to_string().into_bytes(), MsgProps::new())
                    .await
            }));
        }
        for task in tasks {
            match task.await {
                Err(e) => return Err(format!("join error: {}", e)),
                Ok(Err(e)) => return Err(format!("send concurrently error: {}", e)),
                Ok(Ok(())) => (),
            }
        }

        delete_rabbitmq_rsc("queues", QUEUE).await?;
        let result = queue
            .send_msg(b"unroutable".to_vec(), MsgProps::new())
            .await;
        expect_error(result, Error::Unroutable)?;

        put_rabbitmq_rsc(
            "queues",
            QUEUE,
            r#"{"durable":true,"arguments":{"x-max-length":0,"x-overflow":"reject-publish"}}"#,
        )
        .await?;
        let result = queue.send_msg(b"nack".to_vec(), MsgProps::new()).await;
        expect_error(result, Error::Nacked)
    });
    let _ = state.runtime.block_on(delete_rabbitmq_rsc("queues", QUEUE));
    result
}

/// Test publisher confirms of a reliable broadcast sender and closing the channel.
pub fn data_confirm_closed(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    const EXCHANGE: &'static str = "confirm.exchange";
    let opts = AmqpQueueOptions::new(EXCHANGE)
        .reliable(true)
        .broadcast(true);
    let queue = create_sender_rsc(state, opts)?;

    let result = state.runtime.block_on(async {
        // Broadcast messages without receivers are not errors.
        if let Err(e) = queue
            .send_msg(b"no-receiver".to_vec(), MsgProps::new())
            .await
        {
            return Err(format!("send without receivers error: {}", e));
        }

        // The broker closes the channel when publishing to a deleted exchange.
        delete_rabbitmq_rsc("exchanges", EXCHANGE).await?;
        let result = queue.send_msg(b"closed".to_vec(), MsgProps::new()).await;
        expect_error(result, Error::ConnectionLost)?;
        let result = queue
            .send_msg(b"after-closed".to_vec(), MsgProps::new())
            .await;
        expect_error(result, Error::NotConnected)?;

        // The queue reconnects with a new channel and declares the exchange again.
        let mut retry = RETRY_10MS;
        while retry > 0 && queue.status() == Status::Connected {
            time::sleep(Duration::from_millis(10)).await;
            retry = retry - 1;
        }
        wait_connected(&queue, RETRY_10MS).await?;
        if let Err(e) = queue
            .send_msg(b"reconnected".to_vec(), MsgProps::new())
            .await
        {
            return Err(format!("send after reconnecting error: {}", e));
        }
        Ok(())
    });
    let _ = state
        .runtime
        .block_on(delete_rabbitmq_rsc("exchanges", EXCHANGE));
    result
}

/// Test `connect_async()` with success and declare errors.
pub fn connect_async(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    const QUEUE: &'static str = "async.queue";
    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = AmqpQueueOptions::new(QUEUE).reliable(true);
    let mut queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));
    let opts = AmqpQueueOptions::new(format!("{}.conflict", QUEUE));
    let mut conflict = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() conflict error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(conflict.clone()));

    let result = state.runtime.block_on(async {
        put_rabbitmq_rsc(
            "queues",
            "async.queue.conflict",
            r#"{"durable":true,"arguments":{"x-max-length":10}}"#,
        )
        .await?;
        if let Err(e) = conn.connect_async(Duration::from_secs(3)).await {
            return Err(format!("GmqConnection::connect_async() error: {}", e));
        }
        if let Err(e) = queue.connect_async(Duration::from_secs(3)).await {
            return Err(format!("GmqQueue::connect_async() error: {}", e));
        }
        expect(queue.status()).to_equal(Status::Connected)?;

        // The conflict declaration returns the first error instead of the timeout.
        match conflict.connect_async(Duration::from_secs(10)).await {
            Ok(()) => Err("connect to a conflict queue should error".to_string()),
            Err(e) => match e.downcast_ref::<Error>() {
                Some(Error::ConnectTimeout) => Err("should not time out".to_string()),
                _ => Ok(()),
            },
        }
    });
    let _ = state
        .runtime
        .block_on(delete_rabbitmq_rsc("queues", "async.queue.conflict"));
    result
}

/// Test `connect_async()` of the general queue.
pub fn mq_connect_async(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = QueueOptions::Amqp(AmqpQueueOptions::new("async.mq"), &conn);
    let mut queue = match Queue::new(opts) {
        Err(e) => return Err(format!("Queue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));

    state.runtime.block_on(async {
        if let Err(e) = conn.connect_async(Duration::from_secs(3)).await {
            return Err(format!("GmqConnection::connect_async() error: {}", e));
        }
        if let Err(e) = queue.connect_async(Duration::from_secs(3)).await {
            return Err(format!("GmqQueue::connect_async() error: {}", e));
        }
        expect(queue.status()).to_equal(Status::Connected)
    })
}

/// Test that the connection and the queue detect the closing from the broker by events instead of
/// checking every `reconnect_millis`.
pub fn status_watch(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let opts = AmqpConnectionOptions::default().reconnect_millis(10000);
    let mut conn = match AmqpConnection::new(opts) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = AmqpQueueOptions::new("watch.queue").reconnect_millis(10000);
    let mut queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));

    state.runtime.block_on(async {
        if let Err(e) = conn.connect_async(Duration::from_secs(3)).await {
            return Err(format!("GmqConnection::connect_async() error: {}", e));
        }
        if let Err(e) = queue.connect_async(Duration::from_secs(3)).await {
            return Err(format!("GmqQueue::connect_async() error: {}", e));
        }
        let mut conn_status = conn.status_watch();
        let mut queue_status = queue.status_watch();

        close_rabbitmq_connections().await?;
        let timeout = Duration::from_secs(3);
        let result = time::timeout(
            timeout,
            conn_status.wait_for(|s| *s != ConnStatus::Connected),
        )
        .await;
        if !matches!(result, Ok(Ok(_))) {
            return Err("connection not disconnected by events".to_string());
        }
        let result =
            time::timeout(timeout, queue_status.wait_for(|s| *s != Status::Connected)).await;
        if !matches!(result, Ok(Ok(_))) {
            return Err("queue not disconnected by events".to_string());
        }
        Ok(())
    })
}

/// Create connected (optional) connections/queues for testing connections.
fn create_conn_rsc(
    state: &mut TestState,
    resources: &mut Resources,
    handler: Option<Arc<dyn EventHandler>>,
    connect: bool,
) -> Result<(), String> {
    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    resources.conn = vec![Box::new(conn.clone())];
    let opts = AmqpQueueOptions::new("name".to_string()).is_recv(true);
    let mut queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues = vec![Box::new(queue.clone())];
    resources.queues = vec![Box::new(queue.clone())];

    if let Some(handler) = handler {
        queue.set_handler(handler);
    }
    queue.set_msg_handler(Arc::new(TestDummyMsgHandler {}));

    if !connect {
        return Ok(());
    }

    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }
    Ok(())
}

/// Create connected (optional) connections/queues for testing connections.
fn mq_create_conn_rsc(
    state: &mut TestState,
    resources: &mut Resources,
    handler: Option<Arc<dyn EventHandler>>,
    connect: bool,
) -> Result<(), String> {
    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    resources.conn = vec![Box::new(conn.clone())];
    let opts = QueueOptions::Amqp(
        AmqpQueueOptions::new("name".to_string()).is_recv(true),
        &conn,
    );
    let mut queue = match Queue::new(opts) {
        Err(e) => return Err(format!("Queue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues = vec![Box::new(queue.clone())];
    resources.mq_queues = vec![Box::new(queue.clone())];

    if let Some(handler) = handler {
        queue.set_handler(handler);
    }
    queue.set_msg_handler(Arc::new(TestDummyMsgHandler {}));

    if !connect {
        return Ok(());
    }

    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }
    Ok(())
}

/// Create connected (optional) connections/queues for testing messages.
fn create_msg_rsc(
    state: &mut TestState,
    resources: &mut Resources,
    opts: &AmqpQueueOptions,
    receiver_count: usize,
) -> Result<Vec<TestRecvMsgHandler>, String> {
    let conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    resources.conn = vec![Box::new(conn.clone())];
    let mut send_opts = opts.clone();
    send_opts.is_recv = false;
    let queue = match AmqpQueue::new(send_opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() send error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));
    resources.queues.push(Box::new(queue.clone()));

    let mut ret_handlers = vec![];
    for _ in 0..receiver_count {
        let mut recv_opts = opts.clone();
        recv_opts.is_recv = true;
        let mut queue = match AmqpQueue::new(recv_opts, &conn) {
            Err(e) => return Err(format!("AmqpQueue::new() recv error: {}", e)),
            Ok(q) => q,
        };
        state.queues.push(Box::new(queue.clone()));
        resources.queues.push(Box::new(queue.clone()));

        let handler = TestRecvMsgHandler {
            recv_messages: Arc::new(Mutex::new(vec![])),
            ack_errors: Arc::new(Mutex::new(vec![])),
            use_nack: Arc::new(Mutex::new(false)),
            nack_messages: Arc::new(Mutex::new(vec![])),
            nack_errors: Arc::new(Mutex::new(vec![])),
            recv_content_types: Arc::new(Mutex::new(vec![])),
            recv_headers: Arc::new(Mutex::new(vec![])),
        };
        queue.set_msg_handler(Arc::new(handler.clone()));
        ret_handlers.push(handler);
    }

    for conn in resources.conn.iter_mut() {
        if let Err(e) = conn.connect() {
            return Err(format!("GmqConnection::connect() error: {}", e));
        }
    }
    for queue in resources.queues.iter_mut() {
        if let Err(e) = queue.connect() {
            return Err(format!("GmqQueue::connect() error: {}", e));
        }
    }
    Ok(ret_handlers)
}

/// Create a connected sender for testing publisher confirms.
fn create_sender_rsc(state: &mut TestState, opts: AmqpQueueOptions) -> Result<AmqpQueue, String> {
    let mut conn = match AmqpConnection::new(AmqpConnectionOptions::default()) {
        Err(e) => return Err(format!("AmqpConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let mut queue = match AmqpQueue::new(opts, &conn) {
        Err(e) => return Err(format!("AmqpQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));

    if let Err(e) = conn.connect() {
        return Err(format!("GmqConnection::connect() error: {}", e));
    }
    if let Err(e) = queue.connect() {
        return Err(format!("GmqQueue::connect() error: {}", e));
    }
    state.runtime.block_on(wait_connected(&queue, RETRY_10MS))?;
    Ok(queue)
}

async fn wait_connected(queue: &dyn GmqQueue, retry: usize) -> Result<(), String> {
    let mut status = queue.status_watch();
    let timeout = Duration::from_millis(10 * retry as u64);
    match time::timeout(timeout, status.wait_for(|s| *s == Status::Connected)).await {
        Ok(Ok(_)) => Ok(()),
        _ => Err("not connected".to_string()),
    }
}

/// To check the error of `send_msg()`.
fn expect_error(
    result: Result<(), Box<dyn StdError + Send + Sync>>,
    expected: Error,
) -> Result<(), String> {
    match result {
        Ok(()) => Err(format!("should be {}", expected)),
        Err(e) => match e.downcast_ref::<Error>() {
            Some(e) if e.to_string() == expected.to_string() => Ok(()),
            _ => Err(format!("should be {}, not {}", expected, e)),
        },
    }
}

fn get_message(messages: &[Vec<u8>], index: usize) -> Result<String, String> {
    match messages.get(index) {
        None => Err(format!("messages[{}] get none", index)),
        Some(msg) => match str::from_utf8(msg) {
            Err(e) => Err(format!("messages[{}] from UTF8 error: {}", index, e)),
            Ok(msg) => Ok(msg.to_string()),
        },
    }
}

/// To create a RabbitMQ resource with the management API.
async fn put_rabbitmq_rsc(kind: &str, name: &str, body: &'static str) -> Result<(), String> {
    let uri = format!("http://localhost:15672/api/{}/%2f/{}", kind, name);
    let resp = reqwest::Client::new()
        .request(Method::PUT, uri)
        .basic_auth("guest", Some("guest"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("put {} {} error: {}", kind, name, e))?;
    match resp.status() {
        StatusCode::CREATED | StatusCode::NO_CONTENT => Ok(()),
        status => Err(format!("put {} {} with status: {}", kind, name, status)),
    }
}

/// To publish a message to the default exchange with the management API.
async fn publish_rabbitmq_msg(body: &'static str) -> Result<(), String> {
    let uri = "http://localhost:15672/api/exchanges/%2f/amq.default/publish";
    let resp = reqwest::Client::new()
        .request(Method::POST, uri)
        .basic_auth("guest", Some("guest"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("publish error: {}", e))?;
    match resp.status() {
        StatusCode::OK => Ok(()),
        status => Err(format!("publish with status: {}", status)),
    }
}

/// To close all RabbitMQ connections with the management API. The management API may take seconds to
/// list new connections.
async fn close_rabbitmq_connections() -> Result<(), String> {
    let client = reqwest::Client::new();
    for _ in 0..100 {
        let conns = client
            .request(Method::GET, "http://localhost:15672/api/connections")
            .basic_auth("guest", Some("guest"))
            .send()
            .await
            .map_err(|e| format!("list connections error: {}", e))?
            .json::<Vec<ConnectionInfo>>()
            .await
            .map_err(|e| format!("list connections response error: {}", e))?;
        if conns.len() == 0 {
            time::sleep(Duration::from_millis(100)).await;
            continue;
        }
        for conn in conns {
            let uri = format!(
                "http://localhost:15672/api/connections/{}",
                urlencoding::encode(conn.name.as_str())
            );
            client
                .request(Method::DELETE, uri)
                .basic_auth("guest", Some("guest"))
                .send()
                .await
                .map_err(|e| format!("close connection {} error: {}", conn.name, e))?;
        }
        return Ok(());
    }
    Err("no connections to close".to_string())
}

/// To delete a RabbitMQ resource with the management API.
async fn delete_rabbitmq_rsc(kind: &str, name: &str) -> Result<(), String> {
    let uri = format!("http://localhost:15672/api/{}/%2f/{}", kind, name);
    reqwest::Client::new()
        .request(Method::DELETE, uri)
        .basic_auth("guest", Some("guest"))
        .send()
        .await
        .map_err(|e| format!("delete {} {} error: {}", kind, name, e))?;
    Ok(())
}
