use std::{
    collections::HashMap,
    error::Error as StdError,
    str::FromStr,
    sync::{Arc, Mutex},
    time::Duration,
};

use amqprs::{
    connection::{Connection as AmqprsConnection, OpenConnectionArguments},
    error::Error as AmqprsError,
    security::SecurityCredentials,
    tls::TlsAdaptor,
};
use async_trait::async_trait;
use lapin::uri::{AMQPScheme, AMQPUri};
use rustls::ClientConfig;
use tokio::{
    sync::{broadcast, watch},
    task::{self, JoinHandle},
    time,
};
use tokio_rustls::TlsConnector;
use url::{Host, Url};

use crate::{
    ERROR_CAPACITY, Error, ID_SIZE, StatusCell,
    connection::{EventHandler, GmqConnection, Status},
    randomstring,
};

/// Manages an AMQP connection.
#[derive(Clone)]
pub struct AmqpConnection {
    /// Options of the connection.
    opts: InnerOptions,
    /// Connection status.
    status: StatusCell<Status>,
    /// The sender of connection errors.
    errors: broadcast::Sender<Arc<dyn StdError + Send + Sync>>,
    /// Hold the connection instance.
    conn: Arc<Mutex<Option<AmqprsConnection>>>,
    /// Event handlers.
    handlers: Arc<Mutex<HashMap<String, Arc<dyn EventHandler>>>>,
    /// The event loop to manage and monitor the connection instance.
    ev_loop: Arc<Mutex<Option<JoinHandle<()>>>>,
}

/// The connection options.
#[non_exhaustive]
pub struct AmqpConnectionOptions {
    /// Connection URI. Use `amqp|amqps://username:password@host:port/vhost` format.
    ///
    /// Default is `amqp://localhost/%2f`.
    pub uri: String,
    /// Connection timeout in milliseconds.
    ///
    /// Default or zero value is `3000`.
    pub connect_timeout_millis: u64,
    /// Time in milliseconds from disconnection to reconnection.
    ///
    /// Default or zero value is `1000`.
    pub reconnect_millis: u64,
    /// TLS configuration for `amqps`. Use `None` for the default configuration.
    pub tls_config: Option<Arc<ClientConfig>>,
}

/// The validated options for management.
#[derive(Clone)]
struct InnerOptions {
    /// The formatted URI resource.
    args: OpenConnectionArguments,
    /// Connection timeout in milliseconds.
    connect_timeout_millis: u64,
    /// Time in milliseconds from disconnection to reconnection.
    reconnect_millis: u64,
}

/// Default connect timeout in milliseconds.
const DEF_CONN_TIMEOUT_MS: u64 = 3000;
/// Default reconnect time in milliseconds.
const DEF_RECONN_TIME_MS: u64 = 1000;

impl AmqpConnection {
    /// Create a connection instance.
    pub fn new(opts: AmqpConnectionOptions) -> Result<AmqpConnection, String> {
        // `AMQPUri` puts the raw URI with the password in the error message of the cannot-be-a-base
        // URL, so check it first.
        let url = Url::parse(opts.uri.as_str()).map_err(|e| e.to_string())?;
        if url.cannot_be_a_base() {
            return Err("Invalid URL".to_string());
        }
        let mut uri = AMQPUri::from_str(opts.uri.as_str())?;
        if uri.vhost.len() == 0 {
            uri.vhost = "/".to_string();
        }
        // `AMQPUri` uses `localhost` for IPv6 addresses, so get the host from `Url`. amqprs uses the
        // host to build the `host:port` address, so IPv6 addresses need brackets.
        let (host, tls_domain) = match url.host() {
            Some(Host::Ipv6(ip)) => (format!("[{}]", ip), ip.to_string()),
            _ => (uri.authority.host.clone(), uri.authority.host.clone()),
        };
        let mut args = OpenConnectionArguments::default();
        args.host(&host)
            .port(uri.authority.port)
            .credentials(SecurityCredentials::new_plain(
                &uri.authority.userinfo.username,
                &uri.authority.userinfo.password,
            ))
            .virtual_host(&uri.vhost);
        if uri.scheme == AMQPScheme::AMQPS {
            let adaptor = match opts.tls_config {
                None => match TlsAdaptor::without_client_auth(None, tls_domain) {
                    Err(e) => return Err(e.to_string()),
                    Ok(adaptor) => adaptor,
                },
                Some(config) => TlsAdaptor::new(TlsConnector::from(config), tls_domain),
            };
            args.tls_adaptor(adaptor);
        }

        Ok(AmqpConnection {
            opts: InnerOptions {
                args,
                connect_timeout_millis: match opts.connect_timeout_millis {
                    0 => DEF_CONN_TIMEOUT_MS,
                    _ => opts.connect_timeout_millis,
                },
                reconnect_millis: match opts.reconnect_millis {
                    0 => DEF_RECONN_TIME_MS,
                    _ => opts.reconnect_millis,
                },
            },
            status: StatusCell::new(Status::Closed),
            errors: broadcast::channel(ERROR_CAPACITY).0,
            conn: Arc::new(Mutex::new(None)),
            handlers: Arc::new(Mutex::new(HashMap::<String, Arc<dyn EventHandler>>::new())),
            ev_loop: Arc::new(Mutex::new(None)),
        })
    }

    /// To get the raw AMQP connection instance for channel declaration.
    pub(super) fn get_raw_connection(&self) -> Option<AmqprsConnection> {
        match self.conn.lock().unwrap().as_ref() {
            None => None,
            Some(conn) => Some(conn.clone()),
        }
    }
}

#[async_trait]
impl GmqConnection for AmqpConnection {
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

        let conn = { self.conn.lock().unwrap().take() };
        let mut result: Result<(), AmqprsError> = Ok(());
        if let Some(conn) = conn {
            result = conn.close().await;
        }

        self.status.set(Status::Closed);
        let handlers = { (*self.handlers.lock().unwrap()).clone() };
        for (id, handler) in handlers {
            let conn = Arc::new(self.clone());
            task::spawn(async move {
                handler.on_status(id.clone(), conn, Status::Closed).await;
            });
        }

        // TODO: revert to "result?" after amqprs resolved the DropGuard issue.
        // result?;
        let _ = result;
        Ok(())
    }
}

impl AmqpConnectionOptions {
    /// Create options with the connection URI.
    pub fn new(uri: impl Into<String>) -> Self {
        AmqpConnectionOptions {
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

    /// Set the TLS configuration.
    pub fn tls_config(mut self, value: Option<Arc<ClientConfig>>) -> Self {
        self.tls_config = value;
        self
    }
}

impl Default for AmqpConnectionOptions {
    fn default() -> Self {
        AmqpConnectionOptions {
            uri: "amqp://localhost".to_string(),
            connect_timeout_millis: DEF_CONN_TIMEOUT_MS,
            reconnect_millis: DEF_RECONN_TIME_MS,
            tls_config: None,
        }
    }
}

/// To create an event loop runtime task.
fn create_event_loop(conn: &AmqpConnection) -> JoinHandle<()> {
    let this = Arc::new(conn.clone());
    task::spawn(async move {
        loop {
            match this.status() {
                Status::Closing | Status::Closed => break,
                Status::Connecting => {
                    let conn = match time::timeout(
                        Duration::from_millis(this.opts.connect_timeout_millis),
                        AmqprsConnection::open(&this.opts.args),
                    )
                    .await
                    {
                        Err(_) => {
                            let _ = this.errors.send(Arc::new(Error::ConnectTimeout));
                            time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                            continue;
                        }
                        Ok(Err(e)) => {
                            let _ = this.errors.send(Arc::new(e));
                            time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                            continue;
                        }
                        Ok(Ok(conn)) => conn,
                    };
                    // Keep the connection before notifying the status for queues to open channels.
                    {
                        *this.conn.lock().unwrap() = Some(conn);
                    }
                    if !this.status.set_if(Status::Connected, |s| {
                        s != Status::Closing && s != Status::Closed
                    }) {
                        if let Some(conn) = { this.conn.lock().unwrap().take() } {
                            let _ = conn.close().await;
                        }
                        continue;
                    }

                    let handlers = { (*this.handlers.lock().unwrap()).clone() };
                    for (id, handler) in handlers {
                        let conn = this.clone();
                        task::spawn(async move {
                            handler.on_status(id.clone(), conn, Status::Connected).await;
                        });
                    }
                }
                Status::Connected => {
                    let conn = { this.conn.lock().unwrap().clone() };
                    if let Some(conn) = conn {
                        // Wait for the network failure or the closing from the broker. The timer
                        // covers the failure that happens before listening.
                        tokio::select! {
                            _ = conn.listen_network_io_failure() => {}
                            _ = time::sleep(Duration::from_millis(this.opts.reconnect_millis)) => {
                                if conn.is_open() {
                                    continue;
                                }
                            }
                        }
                    }

                    if !this.status.set_if(Status::Disconnected, |s| {
                        s != Status::Closing && s != Status::Closed
                    }) {
                        continue;
                    }
                    let conn = { this.conn.lock().unwrap().take() };
                    if let Some(conn) = conn {
                        let _ = conn.close().await;
                    }

                    let handlers = { (*this.handlers.lock().unwrap()).clone() };
                    for (id, handler) in handlers {
                        let conn = this.clone();
                        task::spawn(async move {
                            handler
                                .on_status(id.clone(), conn, Status::Disconnected)
                                .await;
                        });
                    }
                    time::sleep(Duration::from_millis(this.opts.reconnect_millis)).await;
                    if !this.status.set_if(Status::Connecting, |s| {
                        s != Status::Closing && s != Status::Closed
                    }) {
                        continue;
                    }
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
                Status::Disconnected => {
                    this.status.set(Status::Connecting);
                }
            }
        }
    })
}
