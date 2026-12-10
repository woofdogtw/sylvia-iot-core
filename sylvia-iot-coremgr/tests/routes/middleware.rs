use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing,
};
use axum_test::TestServer;
use laboratory::{SpecContext, Suite, describe, expect};
use serde_json::{Map, Value};

use general_mq::{
    AmqpConnection, AmqpConnectionOptions, AmqpQueueOptions, MqttConnection, MqttConnectionOptions,
    MqttQueueOptions, Queue, QueueOptions,
    connection::GmqConnection,
    queue::{GmqQueue, Message, MessageHandler},
};
use sylvia_iot_corelib::err::ErrResp;
use sylvia_iot_coremgr::{
    libs::mq::{
        Connection,
        msg::{self as mq_msg, DataKind, DataMsg, Message as _},
    },
    routes::middleware::LogService,
};
use tokio::time;

use super::{
    clear_state,
    libs::{TOKEN_MANAGER, create_users_tokens, new_state},
    stop_auth_broker_svc,
};
use crate::{TestState, WAIT_COUNT, WAIT_TICK, libs::mq::emqx};

#[derive(Clone)]
struct TestHandler {
    recv_data: Arc<Mutex<Vec<DataKind>>>,
}

pub const STATE: &'static str = "routes/middleware";
const ERR_STREAM_BODY: &'static str = "{\"code\":\"err_stream\",\"message\":\"stream\"}";

pub fn suite(mqtt_engine: Option<&'static str>, data_host: &'static str) -> Suite<TestState> {
    let suite_name = format!("routes.middleware - {}", data_host);
    describe(suite_name, move |context| {
        context.it("GET", test_get);
        context.it("POST", test_post);
        context.it("PATCH with password", test_patch_password);
        context.it("DELETE for more coverage", test_delete_cover);
        context.it("POST with a large body", test_post_large_body);
        context.it("error responses", test_err_responses);

        context
            .before_all(move |state| {
                state.insert(STATE, new_state(mqtt_engine, Some(data_host)));

                let state = state.get_mut(STATE).unwrap();
                create_users_tokens(state);
                if let Err(e) = create_data_recv_queue(state, data_host) {
                    panic!("{}", e);
                }
            })
            .after_all(after_all_fn)
            .after_each(after_each_fn);
    })
}

fn after_all_fn(state: &mut HashMap<&'static str, TestState>) -> () {
    let state = state.get_mut(STATE).unwrap();
    let _ = state.rumqttd_handles.take();
    let runtime = state.runtime.as_ref().unwrap();

    if let Some(state) = state.routes_state.as_mut() {
        runtime.block_on(async {
            clear_state(state).await;
        });
    }

    if let Some(state) = state.routes_state.as_mut() {
        if let Some(mut q) = state.data_sender.take() {
            runtime.block_on(async {
                if let Err(e) = q.close().await {
                    println!("close data channel {} error: {}", q.name(), e);
                }
            });
        }
    }

    if let Some(mut q) = state.data_queue.take() {
        runtime.block_on(async {
            if let Err(e) = q.close().await {
                println!("close data recv queue {} error: {}", q.name(), e);
            }
        });
    }

    if let Some(conn) = state.mq_conn.take() {
        runtime.block_on(async {
            match conn {
                Connection::Amqp(mut conn, _) => {
                    let _ = conn.close().await;
                }
                Connection::Mqtt(mut conn, _) => {
                    let _ = conn.close().await;
                }
            }
        })
    }

    if let Err(e) = runtime.block_on(async { emqx::after_del_api_key().await }) {
        println!("delete EMQX API key error: {}", e);
    }
    if let Err(e) = runtime.block_on(async { emqx::after_del_superuser().await }) {
        println!("delete EMQX superuser error: {}", e);
    }

    stop_auth_broker_svc(state);
}

fn after_each_fn(state: &mut HashMap<&'static str, TestState>) -> () {
    let state = state.get_mut(STATE).unwrap();

    if let Some(q) = state.data_queue.as_mut() {
        q.clear_handler();
    }
}

impl TestHandler {
    fn new() -> Self {
        TestHandler {
            recv_data: Arc::new(Mutex::new(vec![])),
        }
    }
}

#[async_trait]
impl MessageHandler for TestHandler {
    async fn on_message(&self, _queue: Arc<dyn GmqQueue>, msg: Box<dyn Message>) {
        let _ = msg.ack().await;

        if msg.content_type() != Some(mq_msg::PROTOBUF) {
            println!("unexpected content type: {:?}", msg.content_type());
            return;
        }
        let data = match DataMsg::decode(msg.payload()) {
            Err(e) => {
                println!("decode error: {}", e);
                return;
            }
            Ok(data) => match data.kind {
                None => return,
                Some(kind) => kind,
            },
        };
        {
            self.recv_data.lock().unwrap().push(data);
        }
    }
}

fn test_get(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let auth_uri = state.auth_uri.as_ref().unwrap();
    let data_sender = state.routes_state.as_ref().unwrap().data_sender.clone();
    let client = state.client.as_ref().unwrap();

    let app = Router::new()
        .route("/", routing::get(dummy_handler))
        .layer(LogService::new(
            client.clone(),
            auth_uri.clone(),
            data_sender,
        ));
    let server = TestServer::new(app);

    let data_recv_queue = state.data_queue.as_mut().unwrap();
    let handler = TestHandler::new();
    data_recv_queue.set_msg_handler(Arc::new(handler.clone()));

    let req = server.get("/").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        return Err(format!("status {}, body: {:?}", status, resp.text()));
    }

    runtime.block_on(async {
        let mut is_data_recv = false;
        for _ in 0..WAIT_COUNT {
            if { handler.recv_data.lock().unwrap().pop() }.is_some() {
                is_data_recv = true;
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        expect(is_data_recv).to_equal(false)
    })
}

fn test_post(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let auth_uri = state.auth_uri.as_ref().unwrap();
    let data_sender = state.routes_state.as_ref().unwrap().data_sender.clone();
    let client = state.client.as_ref().unwrap();

    let app = Router::new()
        .route("/", routing::post(dummy_handler))
        .layer(LogService::new(
            client.clone(),
            auth_uri.clone(),
            data_sender,
        ));
    let server = TestServer::new(app);

    let data_recv_queue = state.data_queue.as_mut().unwrap();
    let handler = TestHandler::new();
    data_recv_queue.set_msg_handler(Arc::new(handler.clone()));

    let mut req_body = Map::<String, Value>::new();
    let mut req_data = Map::<String, Value>::new();
    req_data.insert("key".to_string(), Value::String("value".to_string()));
    req_body.insert("data".to_string(), Value::Object(req_data));
    let req = server
        .post("/")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&req_body);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        return Err(format!("status {}, body: {:?}", status, resp.text()));
    }

    runtime.block_on(async {
        let mut data_recv = None;
        for _ in 0..WAIT_COUNT {
            if let Some(d) = { handler.recv_data.lock().unwrap().pop() } {
                data_recv = Some(d);
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        expect(data_recv.is_some()).to_equal(true)?;
        let d = data_recv.unwrap();
        match d {
            DataKind::Operation(data) => {
                expect(data.latency_ms >= 0).to_equal(true)?;
                expect(data.user_id.as_str()).to_equal("manager")?;
                let body = data.body.as_deref().map(|b| mq_msg::bytes_to_json(b));
                expect(body).to_equal(Some(Ok(req_body)))?;
            }
        }
        Ok(())
    })
}

fn test_patch_password(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let auth_uri = state.auth_uri.as_ref().unwrap();
    let data_sender = state.routes_state.as_ref().unwrap().data_sender.clone();
    let client = state.client.as_ref().unwrap();

    let app = Router::new()
        .route("/", routing::patch(dummy_handler))
        .layer(LogService::new(
            client.clone(),
            auth_uri.clone(),
            data_sender,
        ));
    let server = TestServer::new(app);

    let data_recv_queue = state.data_queue.as_mut().unwrap();
    let handler = TestHandler::new();
    data_recv_queue.set_msg_handler(Arc::new(handler.clone()));

    let mut req_body = Map::<String, Value>::new();
    let mut req_data = Map::<String, Value>::new();
    req_data.insert("password".to_string(), Value::String("value".to_string()));
    req_body.insert("data".to_string(), Value::Object(req_data));
    let req = server
        .patch("/")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&req_body);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        return Err(format!("status {}, body: {:?}", status, resp.text()));
    }
    let mut req_data = Map::<String, Value>::new();
    req_data.insert("password".to_string(), Value::String("".to_string()));
    req_body.insert("data".to_string(), Value::Object(req_data));

    runtime.block_on(async {
        let mut data_recv = None;
        for _ in 0..WAIT_COUNT {
            if let Some(d) = { handler.recv_data.lock().unwrap().pop() } {
                data_recv = Some(d);
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        expect(data_recv.is_some()).to_equal(true)?;
        let d = data_recv.unwrap();
        match d {
            DataKind::Operation(data) => {
                expect(data.latency_ms >= 0).to_equal(true)?;
                expect(data.user_id.as_str()).to_equal("manager")?;
                let body = data.body.as_deref().map(|b| mq_msg::bytes_to_json(b));
                expect(body).to_equal(Some(Ok(req_body)))?;
            }
        }
        Ok(())
    })
}

fn test_delete_cover(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let auth_uri = state.auth_uri.as_ref().unwrap();
    let data_sender = state.routes_state.as_ref().unwrap().data_sender.clone();
    let client = state.client.as_ref().unwrap();

    let app = Router::new()
        .route("/", routing::delete(dummy_err_handler))
        .layer(LogService::new(
            client.clone(),
            auth_uri.clone(),
            data_sender,
        ));
    let server = TestServer::new(app);

    let data_recv_queue = state.data_queue.as_mut().unwrap();
    let handler = TestHandler::new();
    data_recv_queue.set_msg_handler(Arc::new(handler.clone()));

    let req = server.delete("/");
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::BAD_REQUEST {
        return Err(format!("status {}, body: {:?}", status, resp.text()));
    }

    let req = server.delete("/").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str("Bearer ").unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::BAD_REQUEST {
        return Err(format!("status {}, body: {:?}", status, resp.text()));
    }

    let req = server.delete("/").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str("Bearer test").unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::BAD_REQUEST {
        return Err(format!("status {}, body: {:?}", status, resp.text()));
    }

    runtime.block_on(async {
        let mut is_data_recv = false;
        for _ in 0..WAIT_COUNT {
            if { handler.recv_data.lock().unwrap().pop() }.is_some() {
                is_data_recv = true;
                break;
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        expect(is_data_recv).to_equal(false)
    })
}

/// The middleware rejects bodies larger than 2 MiB and logs the accepted one.
fn test_post_large_body(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let auth_uri = state.auth_uri.as_ref().unwrap();
    let data_sender = state.routes_state.as_ref().unwrap().data_sender.clone();
    let client = state.client.as_ref().unwrap();

    let app = Router::new()
        .route("/", routing::post(dummy_handler))
        .layer(LogService::new(
            client.clone(),
            auth_uri.clone(),
            data_sender,
        ));
    let server = TestServer::new(app);

    let data_recv_queue = state.data_queue.as_mut().unwrap();
    let handler = TestHandler::new();
    data_recv_queue.set_msg_handler(Arc::new(handler.clone()));

    let req = server
        .post("/")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .text("0".repeat(2 * 1024 * 1024 + 1));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;

    let req = server
        .post("/")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .text("0".repeat(2 * 1024 * 1024));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;

    // Wait for the log so that it does not reach the handlers of the following tests.
    let data = runtime.block_on(async {
        for _ in 0..WAIT_COUNT {
            if let Some(d) = { handler.recv_data.lock().unwrap().pop() } {
                return Some(d);
            }
            time::sleep(Duration::from_millis(WAIT_TICK)).await;
        }
        None
    });
    match data {
        None => Err("accepted request not logged".to_string()),
        Some(DataKind::Operation(data)) => {
            expect(data.path.as_str()).to_equal("/")?;
            expect(data.status).to_equal(StatusCode::NO_CONTENT.as_u16() as i32)
        }
    }
}

/// The middleware logs the code and the message of error responses without changing the bodies.
fn test_err_responses(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let mut state = context.state.borrow_mut();
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let auth_uri = state.auth_uri.as_ref().unwrap();
    let data_sender = state.routes_state.as_ref().unwrap().data_sender.clone();
    let client = state.client.as_ref().unwrap();

    let app = Router::new()
        .route("/json", routing::post(err_json_handler))
        .route("/no-message", routing::post(err_no_message_handler))
        .route("/text", routing::post(err_text_handler))
        .route("/large", routing::post(err_large_handler))
        .route("/stream", routing::post(err_stream_handler))
        .route("/stream-no-len", routing::post(err_stream_no_len_handler))
        .layer(LogService::new(
            client.clone(),
            auth_uri.clone(),
            data_sender,
        ));
    let server = TestServer::new(app);

    let data_recv_queue = state.data_queue.as_mut().unwrap();
    let handler = TestHandler::new();
    data_recv_queue.set_msg_handler(Arc::new(handler.clone()));

    let large_body = "0".repeat(64 * 1024 + 1);
    let cases = vec![
        ("/json", None, Some("err_param"), Some("message")),
        (
            "/no-message",
            Some("{\"code\":\"err_param\"}"),
            Some("err_param"),
            None,
        ),
        ("/text", Some("text"), None, None),
        ("/large", Some(large_body.as_str()), None, None),
        (
            "/stream",
            Some(ERR_STREAM_BODY),
            Some("err_stream"),
            Some("stream"),
        ),
        ("/stream-no-len", Some(ERR_STREAM_BODY), None, None),
    ];
    for (path, body, code, message) in cases {
        {
            handler.recv_data.lock().unwrap().clear();
        }
        let req = server.post(path).add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        );
        let resp = runtime.block_on(async { req.await });
        expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;
        if let Some(body) = body {
            expect(resp.text().as_str()).to_equal(body)?;
        }

        // Skip delayed or duplicate messages of other paths.
        let data = runtime.block_on(async {
            for _ in 0..WAIT_COUNT {
                {
                    let mut recv_data = handler.recv_data.lock().unwrap();
                    let pos = recv_data.iter().position(|d| match d {
                        DataKind::Operation(data) => data.path.ends_with(path),
                    });
                    if let Some(pos) = pos {
                        return Some(recv_data.remove(pos));
                    }
                }
                time::sleep(Duration::from_millis(WAIT_TICK)).await;
            }
            None
        });
        match data {
            None => return Err(format!("{} not logged", path)),
            Some(DataKind::Operation(data)) => {
                expect(data.err_code.as_deref()).to_equal(code)?;
                expect(data.err_message.as_deref()).to_equal(message)?;
            }
        }
    }
    Ok(())
}

async fn dummy_handler() -> impl IntoResponse {
    StatusCode::NO_CONTENT
}

async fn dummy_err_handler() -> impl IntoResponse {
    StatusCode::BAD_REQUEST
}

async fn err_json_handler() -> impl IntoResponse {
    ErrResp::ErrParam(Some("message".to_string())).into_response()
}

async fn err_no_message_handler() -> impl IntoResponse {
    (StatusCode::BAD_REQUEST, "{\"code\":\"err_param\"}")
}

async fn err_text_handler() -> impl IntoResponse {
    (StatusCode::BAD_REQUEST, "text")
}

async fn err_large_handler() -> impl IntoResponse {
    (StatusCode::BAD_REQUEST, "0".repeat(64 * 1024 + 1))
}

async fn err_stream_handler() -> Response {
    let body = ERR_STREAM_BODY;
    let stream = futures::stream::once(async move { Ok::<_, std::io::Error>(Bytes::from(body)) });
    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .header(header::CONTENT_LENGTH, body.len())
        .body(Body::from_stream(stream))
        .unwrap()
}

async fn err_stream_no_len_handler() -> Response {
    let body = ERR_STREAM_BODY;
    let stream = futures::stream::once(async move { Ok::<_, std::io::Error>(Bytes::from(body)) });
    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .body(Body::from_stream(stream))
        .unwrap()
}

fn create_data_recv_queue(state: &mut TestState, data_host: &'static str) -> Result<(), String> {
    if data_host.starts_with("mqtt") {
        let runtime = state.runtime.as_ref().unwrap();
        if let Err(e) = runtime.block_on(async { emqx::before_add_superuser().await }) {
            println!("create EMQX superuser error: {}", e);
        }
        let opts = MqttConnectionOptions::new(data_host.to_string());
        let mut conn = MqttConnection::new(opts)?;
        if let Err(e) = conn.connect() {
            return Err(format!("create MQTT data recv connection error: {}", e));
        }
        state.mq_conn = Some(Connection::Mqtt(conn.clone(), Arc::new(Mutex::new(0))));
        let opts = MqttQueueOptions::new("coremgr.data".to_string())
            .is_recv(true)
            .reliable(true)
            .broadcast(false);
        let mut q = Queue::new(QueueOptions::Mqtt(opts, &conn))?;
        q.set_msg_handler(Arc::new(TestHandler::new()));
        if let Err(e) = q.connect() {
            return Err(format!("create MQTT data recv queue error: {}", e));
        }
        state.data_queue = Some(q);
    } else {
        let opts = AmqpConnectionOptions::new(data_host.to_string());
        let mut conn = AmqpConnection::new(opts)?;
        if let Err(e) = conn.connect() {
            return Err(format!("create AMQP data recv connection error: {}", e));
        }
        state.mq_conn = Some(Connection::Amqp(conn.clone(), Arc::new(Mutex::new(0))));
        let opts = AmqpQueueOptions::new("coremgr.data".to_string())
            .is_recv(true)
            .reliable(true)
            .broadcast(false);
        let mut q = Queue::new(QueueOptions::Amqp(opts, &conn))?;
        q.set_msg_handler(Arc::new(TestHandler::new()));
        if let Err(e) = q.connect() {
            return Err(format!("create AMQP data recv queue error: {}", e));
        }
        state.data_queue = Some(q);
    }
    Ok(())
}
