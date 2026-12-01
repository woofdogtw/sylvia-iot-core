use std::{
    error::Error as StdError,
    str,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use laboratory::{SpecContext, expect};
use tokio::{task, time};

use general_mq::{
    Error as GmqError, MqttConnection, MqttConnectionOptions, MqttQueue, MqttQueueOptions,
    MsgProps, Queue, QueueOptions,
    connection::{GmqConnection, Status as ConnStatus},
    queue::{EventHandler, GmqQueue, Message, MessageHandler, Status},
    randomstring,
};

use super::{STATE, TestState};

#[derive(Default)]
struct Resources {
    pub conn: Vec<Box<MqttConnection>>,
    pub queues: Vec<Box<MqttQueue>>,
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

#[derive(Clone)]
struct TestHoldMsgHandler {
    pub messages: Arc<Mutex<Vec<Box<dyn Message>>>>,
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

#[async_trait]
impl MessageHandler for TestHoldMsgHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, msg: Box<dyn Message>) {
        self.messages.lock().unwrap().push(msg);
    }
}

/// Test default options.
pub fn new_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = MqttQueueOptions::new("name".to_string())
        .reconnect_millis(0)
        .confirm_timeout_millis(0);
    let queue = MqttQueue::new(opts, &conn);
    expect(queue.is_ok()).to_equal(true)
}

/// Test options with wrong values.
pub fn new_wrong_opts(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = MqttQueueOptions::new("".to_string());
    let queue = MqttQueue::new(opts, &conn);
    expect(queue.is_err()).to_equal(true)?;

    let opts = MqttQueueOptions::new("A@".to_string());
    let queue = MqttQueue::new(opts, &conn);
    expect(queue.is_err()).to_equal(true)
}

/// Test queue properties after `new()`.
pub fn properties(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = MqttQueueOptions::new("name-send".to_string());
    let queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    if queue.name() != "name-send" {
        return Err("send name error".to_string());
    } else if queue.is_recv() {
        return Err("send queue not send".to_string());
    } else if queue.status() != Status::Closed {
        return Err("send queue status not Closed".to_string());
    }

    let opts = MqttQueueOptions::new("name-recv".to_string()).is_recv(true);
    let queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() error: {}", e)),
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

    let mut conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = MqttQueueOptions::new("name".to_string()).is_recv(true);
    let mut queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() error: {}", e)),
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

    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = MqttQueueOptions::new("name".to_string()).is_recv(true);
    let mut queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() error: {}", e)),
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

    let mut conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = MqttQueueOptions::new("name".to_string()).reconnect_millis(3000);
    let mut queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() error: {}", e)),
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

    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = MqttQueueOptions::new("name".to_string()).is_recv(true);
    let mut queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() recv error: {}", e)),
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

    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = MqttQueueOptions::new("name".to_string()).is_recv(false);
    let queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() send error: {}", e)),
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

/// Test default options.
pub fn mq_new_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Mqtt(
        MqttQueueOptions::new("name".to_string()).reconnect_millis(0),
        &conn,
    );
    let queue = Queue::new(opts);
    expect(queue.is_ok()).to_equal(true)
}

/// Test options with wrong values.
pub fn mq_new_wrong_opts(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Mqtt(MqttQueueOptions::new("".to_string()), &conn);
    let queue = Queue::new(opts);
    expect(queue.is_err()).to_equal(true)?;

    let opts = QueueOptions::Mqtt(MqttQueueOptions::new("A@".to_string()), &conn);
    let queue = Queue::new(opts);
    expect(queue.is_err()).to_equal(true)
}

/// Test queue properties after `new()`.
pub fn mq_properties(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Mqtt(MqttQueueOptions::new("name-send".to_string()), &conn);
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

    let opts = QueueOptions::Mqtt(
        MqttQueueOptions::new("name-recv".to_string()).is_recv(true),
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

    let mut conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = QueueOptions::Mqtt(
        MqttQueueOptions::new("name".to_string()).is_recv(true),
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

    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = QueueOptions::Mqtt(
        MqttQueueOptions::new("name".to_string()).is_recv(true),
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

    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Mqtt(
        MqttQueueOptions::new("name".to_string()).is_recv(true),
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

    let conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };

    let opts = QueueOptions::Mqtt(
        MqttQueueOptions::new("name".to_string()).is_recv(false),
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
    expect(
        queue
            .check_msg_size(3 * 1024 * 1024, &MsgProps::new())
            .is_err(),
    )
    .to_equal(true)?;

    // The default maximum packet size is 1 MiB.
    match state
        .runtime
        .block_on(async { queue.send_msg(vec![0; 1024 * 1024], MsgProps::new()).await })
    {
        Err(e) => match e.downcast_ref::<GmqError>() {
            Some(GmqError::PacketTooLarge) => (),
            _ => return Err(format!("send too large packet with wrong error: {}", e)),
        },
        Ok(()) => return Err("send too large packet should error".to_string()),
    }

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

    let opts = MqttQueueOptions::new("name".to_string())
        .shared_prefix(Some("$share/general-mq/".to_string()));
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

/// Send data with and without the content type and headers.
pub fn data_content_type(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = MqttQueueOptions::new("name".to_string()).reliable(true);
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
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            if handler.recv_messages.lock().unwrap().len() == 3 {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!(
                "received {}/3 messages",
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
        ])
    })
}

/// Send unicast data to 3 receivers.
pub fn data_unicast_1to3(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = MqttQueueOptions::new("name".to_string())
        .shared_prefix(Some("$share/general-mq/".to_string()));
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

    let opts = MqttQueueOptions::new("name".to_string()).broadcast(true);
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

    let opts = MqttQueueOptions::new("name".to_string()).broadcast(true);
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

    let opts = MqttQueueOptions::new("name".to_string()).reliable(true);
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
        let mut retry = 300;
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

/// Send unreliable data by sending data to a closed queue then it MAY receive after connecting.
pub fn data_best_effort(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = MqttQueueOptions::new("name".to_string()).reliable(false);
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
        Ok(())
    })
}

/// Test `nack()`, which does nothing for MQTT.
pub fn data_nack(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let mut resources = Resources::default();

    let opts = MqttQueueOptions::new("name".to_string()).reliable(true);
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
        for _ in 0..150 {
            time::sleep(Duration::from_millis(10)).await;
            if handler.nack_messages.lock().unwrap().len() == 1 {
                let msg = get_message(handler.nack_messages.lock().unwrap().as_slice(), 0)?;
                expect(msg.as_str()).to_equal("1")?;
                return expect(handler.nack_errors.lock().unwrap().len()).to_equal(0);
            }
        }
        Err(format!("cannot receive 1 for nack"))
    })
}

/// Test sending messages with the packet size limit.
/// Test `connect_async()` that waits for the SUBACK of a receiver.
pub fn connect_async(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let mut conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    let opts = MqttQueueOptions::new("async-queue").is_recv(true);
    let mut queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() error: {}", e)),
        Ok(q) => q,
    };
    queue.set_msg_handler(Arc::new(TestDummyMsgHandler {}));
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

/// Test that the broker stops sending messages after reaching the receive maximum until the
/// receiver acknowledges messages.
pub fn data_receive_maximum(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    let name = "receive-max";
    let conn_opts =
        MqttConnectionOptions::default().client_id(Some(format!("sender-{}", randomstring(8))));
    let mut send_conn = match MqttConnection::new(conn_opts) {
        Err(e) => return Err(format!("MqttConnection::new() send error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn.push(Box::new(send_conn.clone()));
    let conn_opts = MqttConnectionOptions::default()
        .client_id(Some(format!("receiver-{}", randomstring(8))))
        .receive_maximum(1);
    let mut recv_conn = match MqttConnection::new(conn_opts) {
        Err(e) => return Err(format!("MqttConnection::new() recv error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn.push(Box::new(recv_conn.clone()));

    let opts = MqttQueueOptions::new(name).reliable(true).broadcast(true);
    let mut send_queue = match MqttQueue::new(opts.clone(), &send_conn) {
        Err(e) => return Err(format!("MqttQueue::new() send error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(send_queue.clone()));
    let mut recv_queue = match MqttQueue::new(opts.is_recv(true), &recv_conn) {
        Err(e) => return Err(format!("MqttQueue::new() recv error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(recv_queue.clone()));
    let handler = TestHoldMsgHandler {
        messages: Arc::new(Mutex::new(vec![])),
    };
    recv_queue.set_msg_handler(Arc::new(handler.clone()));

    if let Err(e) = send_conn.connect() {
        return Err(format!("GmqConnection::connect() send error: {}", e));
    }
    if let Err(e) = recv_conn.connect() {
        return Err(format!("GmqConnection::connect() recv error: {}", e));
    }
    if let Err(e) = send_queue.connect() {
        return Err(format!("GmqQueue::connect() send error: {}", e));
    }
    if let Err(e) = recv_queue.connect() {
        return Err(format!("GmqQueue::connect() recv error: {}", e));
    }

    state.runtime.block_on(async move {
        wait_connected(&send_queue, RETRY_10MS).await?;
        wait_connected(&recv_queue, RETRY_10MS).await?;

        for payload in ["1", "2"] {
            if let Err(e) = send_queue
                .send_msg(payload.as_bytes().to_vec(), MsgProps::new())
                .await
            {
                return Err(format!("send {} error: {}", payload, e));
            }
        }

        // Only the first message is received before acknowledging.
        time::sleep(Duration::from_millis(500)).await;
        let first = {
            let mut messages = handler.messages.lock().unwrap();
            if messages.len() != 1 {
                return Err(format!("should receive 1 message, not {}", messages.len()));
            }
            messages.remove(0)
        };
        expect(first.payload()).to_equal(b"1".as_slice())?;
        if let Err(e) = first.ack().await {
            return Err(format!("ack 1 error: {}", e));
        }
        // Acknowledging again is skipped and does not close the connection.
        if let Err(e) = first.ack().await {
            return Err(format!("ack 1 again error: {}", e));
        }

        let mut second = None;
        for _ in 0..150 {
            time::sleep(Duration::from_millis(10)).await;
            let mut messages = handler.messages.lock().unwrap();
            if messages.len() > 0 {
                second = Some(messages.remove(0));
                break;
            }
        }
        let second = match second {
            None => return Err("cannot receive 2".to_string()),
            Some(second) => second,
        };
        expect(second.payload()).to_equal(b"2".as_slice())?;
        expect(recv_conn.status()).to_equal(ConnStatus::Connected)?;

        // Acknowledging after closing the connection is skipped.
        if let Err(e) = recv_conn.close().await {
            return Err(format!("close recv connection error: {}", e));
        }
        if let Err(e) = second.ack().await {
            return Err(format!("ack 2 after closing error: {}", e));
        }
        Ok(())
    })
}

pub fn data_packet_size(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();

    const MAX_PACKET_SIZE: usize = 1024;
    let name = "name";

    let conn_opts = MqttConnectionOptions::default()
        .client_id(Some(format!("sender-{}", randomstring(8))))
        .max_packet_size(MAX_PACKET_SIZE);
    let mut send_conn = match MqttConnection::new(conn_opts) {
        Err(e) => return Err(format!("MqttConnection::new() send error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn.push(Box::new(send_conn.clone()));
    let conn_opts =
        MqttConnectionOptions::default().client_id(Some(format!("receiver-{}", randomstring(8))));
    let mut recv_conn = match MqttConnection::new(conn_opts) {
        Err(e) => return Err(format!("MqttConnection::new() recv error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn.push(Box::new(recv_conn.clone()));

    let mut queues = vec![];
    for reliable in [false, true] {
        let opts = MqttQueueOptions::new(name.to_string())
            .reliable(reliable)
            .broadcast(true);
        let queue = match MqttQueue::new(opts, &send_conn) {
            Err(e) => return Err(format!("MqttQueue::new() send error: {}", e)),
            Ok(q) => q,
        };
        state.queues.push(Box::new(queue.clone()));
        queues.push(queue);
    }
    let opts = MqttQueueOptions::new(name.to_string())
        .is_recv(true)
        .broadcast(true);
    let mut recv_queue = match MqttQueue::new(opts, &recv_conn) {
        Err(e) => return Err(format!("MqttQueue::new() recv error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(recv_queue.clone()));
    let handler = TestRecvMsgHandler {
        recv_messages: Arc::new(Mutex::new(vec![])),
        ack_errors: Arc::new(Mutex::new(vec![])),
        use_nack: Arc::new(Mutex::new(false)),
        nack_messages: Arc::new(Mutex::new(vec![])),
        nack_errors: Arc::new(Mutex::new(vec![])),
        recv_content_types: Arc::new(Mutex::new(vec![])),
        recv_headers: Arc::new(Mutex::new(vec![])),
    };
    recv_queue.set_msg_handler(Arc::new(handler.clone()));

    if let Err(e) = send_conn.connect() {
        return Err(format!("GmqConnection::connect() send error: {}", e));
    }
    if let Err(e) = recv_conn.connect() {
        return Err(format!("GmqConnection::connect() recv error: {}", e));
    }
    for queue in queues.iter_mut() {
        if let Err(e) = queue.connect() {
            return Err(format!("GmqQueue::connect() send error: {}", e));
        }
    }
    if let Err(e) = recv_queue.connect() {
        return Err(format!("GmqQueue::connect() recv error: {}", e));
    }

    // Fixed header (1 byte) + Remaining Length (2 bytes) + topic length (2 bytes) + topic +
    // properties length (1 byte), and the packet identifier (2 bytes) for QoS 1.
    let qos0_payload_len = MAX_PACKET_SIZE - 3 - 2 - name.len() - 1;
    let qos1_payload_len = qos0_payload_len - 2;

    state.runtime.block_on(async move {
        for queue in queues.iter() {
            wait_connected(queue, RETRY_10MS).await?;
        }
        wait_connected(&recv_queue, RETRY_10MS).await?;

        // The content type property: identifier (1 byte) + string length (2 bytes) + string.
        let ct = MsgProps::new().content_type(Some("abc"));
        let ct_len = 1 + 2 + 3;
        // The user property: identifier (1 byte) + key length (2 bytes) + key + value length (2
        // bytes) + value.
        let header = MsgProps::new().header("k", "vv");
        let header_len = 1 + 2 + 1 + 2 + 2;
        let none = MsgProps::new();
        let dataset = [
            (&queues[0], qos0_payload_len + 1, false, &none),
            (&queues[1], qos1_payload_len + 1, false, &none),
            (&queues[1], qos0_payload_len, false, &none),
            (&queues[0], qos0_payload_len - ct_len + 1, false, &ct),
            (
                &queues[0],
                qos0_payload_len - header_len + 1,
                false,
                &header,
            ),
            (&queues[0], qos0_payload_len, true, &none),
            (&queues[1], qos1_payload_len, true, &none),
            (&queues[0], qos0_payload_len - ct_len, true, &ct),
            (&queues[0], qos0_payload_len - header_len, true, &header),
        ];
        for (queue, len, ok, props) in dataset {
            match queue.check_msg_size(len, props) {
                Err(GmqError::PacketTooLarge) => {
                    if ok {
                        return Err(format!("check {} bytes should be ok", len));
                    }
                }
                Err(e) => return Err(format!("check {} bytes with wrong error: {}", len, e)),
                Ok(()) => {
                    if !ok {
                        return Err(format!("check {} bytes should error", len));
                    }
                }
            }
            match queue.send_msg(vec![b'a'; len], props.clone()).await {
                Err(e) => {
                    if ok {
                        return Err(format!("send {} bytes error: {}", len, e));
                    }
                    match e.downcast_ref::<GmqError>() {
                        Some(GmqError::PacketTooLarge) => (),
                        _ => return Err(format!("send {} bytes with wrong error: {}", len, e)),
                    }
                }
                Ok(()) => {
                    if !ok {
                        return Err(format!("send {} bytes should error", len));
                    }
                }
            }
        }

        // The connection will be closed and the messages will be lost if the packets exceed the
        // limit of rumqttc.
        let mut len = 0;
        let mut retry = 150;
        while retry > 0 {
            time::sleep(Duration::from_millis(10)).await;
            {
                len = handler.recv_messages.lock().unwrap().len();
            }
            if len == 4 {
                break;
            }
            retry = retry - 1;
        }
        if retry == 0 {
            return Err(format!("received {}/4 messages", len));
        }
        let messages = handler.recv_messages.lock().unwrap();
        let mut lens: Vec<usize> = messages.iter().map(|m| m.len()).collect();
        lens.sort();
        let mut expect_lens = vec![
            qos0_payload_len - ct_len,
            qos0_payload_len - header_len,
            qos1_payload_len,
            qos0_payload_len,
        ];
        expect_lens.sort();
        expect(lens).to_equal(expect_lens)
    })
}

/// Create connected (optional) connections/queues for testing connections.
fn create_conn_rsc(
    state: &mut TestState,
    resources: &mut Resources,
    handler: Option<Arc<dyn EventHandler>>,
    connect: bool,
) -> Result<(), String> {
    let mut conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    resources.conn = vec![Box::new(conn.clone())];
    let opts = MqttQueueOptions::new("name".to_string()).is_recv(true);
    let mut queue = match MqttQueue::new(opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() error: {}", e)),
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
    let mut conn = match MqttConnection::new(MqttConnectionOptions::default()) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    resources.conn = vec![Box::new(conn.clone())];
    let opts = QueueOptions::Mqtt(
        MqttQueueOptions::new("name".to_string()).is_recv(true),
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
    opts: &MqttQueueOptions,
    receiver_count: usize,
) -> Result<Vec<TestRecvMsgHandler>, String> {
    let conn_opts =
        MqttConnectionOptions::default().client_id(Some(format!("sender-{}", randomstring(8))));
    let conn = match MqttConnection::new(conn_opts) {
        Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
        Ok(conn) => conn,
    };
    state.conn = vec![Box::new(conn.clone())];
    resources.conn = vec![Box::new(conn.clone())];
    let mut send_opts = opts.clone();
    send_opts.is_recv = false;
    let queue = match MqttQueue::new(send_opts, &conn) {
        Err(e) => return Err(format!("MqttQueue::new() send error: {}", e)),
        Ok(q) => q,
    };
    state.queues.push(Box::new(queue.clone()));
    resources.queues.push(Box::new(queue.clone()));

    let mut ret_handlers = vec![];
    for i in 0..receiver_count {
        let conn_opts = MqttConnectionOptions::default()
            .client_id(match opts.reliable {
                false => Some(format!("receiver-{}-{}", i, randomstring(8))),
                true => Some(format!("receiver-{}", i)),
            })
            .clean_session(!opts.reliable);
        let conn = match MqttConnection::new(conn_opts) {
            Err(e) => return Err(format!("MqttConnection::new() error: {}", e)),
            Ok(conn) => conn,
        };
        state.conn.push(Box::new(conn.clone()));
        resources.conn.push(Box::new(conn.clone()));

        let mut recv_opts = opts.clone();
        recv_opts.is_recv = true;
        let mut queue = match MqttQueue::new(recv_opts, &conn) {
            Err(e) => return Err(format!("MqttQueue::new() recv error: {}", e)),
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

async fn wait_connected(queue: &dyn GmqQueue, retry: usize) -> Result<(), String> {
    let mut status = queue.status_watch();
    let timeout = Duration::from_millis(10 * retry as u64);
    match time::timeout(timeout, status.wait_for(|s| *s == Status::Connected)).await {
        Ok(Ok(_)) => Ok(()),
        _ => Err("not connected".to_string()),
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
