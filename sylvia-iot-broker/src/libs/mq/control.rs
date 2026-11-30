use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use rustls::ClientConfig;
use url::Url;

use general_mq::{
    AmqpQueueOptions, MqttQueueOptions, Queue, QueueOptions,
    queue::{EventHandler, GmqQueue, Message, MessageHandler},
};

use super::{
    Connection, get_connection,
    msg::{BrokerCtrl, BrokerCtrlOp, Format, Message as _},
};

const QUEUE_PREFIX: &'static str = "broker.ctrl";

/// The default prefetch value for AMQP and the receive maximum for MQTT.
const DEF_PREFETCH: u16 = 100;

/// To create a broadcast queue for a function to send or receive control messages.
pub fn new(
    conn_pool: Arc<Mutex<HashMap<String, Connection>>>,
    host_uri: &Url,
    tls_config: Option<Arc<ClientConfig>>,
    prefetch: Option<u16>,
    func_name: &str,
    is_recv: bool,
    handler: Arc<dyn EventHandler>,
    msg_handler: Arc<dyn MessageHandler>,
) -> Result<Queue, String> {
    if func_name.len() == 0 {
        return Err("`func_name` cannot be empty for control queue".to_string());
    }

    let conn = get_connection(&conn_pool, host_uri, tls_config, prefetch)?;
    let mut queue = match conn {
        Connection::Amqp(conn, counter) => {
            let prefetch = match prefetch {
                None => DEF_PREFETCH,
                Some(prefetch) => match prefetch {
                    0 => DEF_PREFETCH,
                    _ => prefetch,
                },
            };
            let opts = QueueOptions::Amqp(
                AmqpQueueOptions::new(format!("{}.{}", QUEUE_PREFIX, func_name))
                    .is_recv(is_recv)
                    .reliable(true)
                    .broadcast(true)
                    .prefetch(prefetch),
                &conn,
            );
            {
                *counter.lock().unwrap() += 1;
            }
            Queue::new(opts)?
        }
        Connection::Mqtt(conn, counter) => {
            let opts = QueueOptions::Mqtt(
                MqttQueueOptions::new(format!("{}.{}", QUEUE_PREFIX, func_name))
                    .is_recv(is_recv)
                    .reliable(true)
                    .broadcast(true),
                &conn,
            );
            {
                *counter.lock().unwrap() += 1;
            }
            Queue::new(opts)?
        }
    };
    queue.set_handler(handler);
    if is_recv {
        queue.set_msg_handler(msg_handler);
    }
    if let Err(e) = queue.connect() {
        return Err(e.to_string());
    }
    Ok(queue)
}

/// To encode the control message in Protobuf.
pub fn encode(op: BrokerCtrlOp) -> Vec<u8> {
    BrokerCtrl {
        operation: Some(op),
    }
    .encode_to_vec()
}

/// To decode the Protobuf control message. Returns `Ok(None)` for JSON messages (no content type)
/// to be parsed by the caller.
pub fn decode(msg: &dyn Message) -> Result<Option<BrokerCtrlOp>, String> {
    match Format::from_content_type(msg.content_type()) {
        None => Err(format!("unknown content type {:?}", msg.content_type())),
        Some(Format::Json) => Ok(None),
        Some(Format::Protobuf) => match BrokerCtrl::decode(msg.payload()) {
            Err(e) => Err(e.to_string()),
            Ok(ctrl) => match ctrl.operation {
                None => Err("no operation".to_string()),
                Some(op) => Ok(Some(op)),
            },
        },
    }
}
