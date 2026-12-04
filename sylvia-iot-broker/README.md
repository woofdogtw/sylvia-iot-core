[![crates.io](https://img.shields.io/crates/v/sylvia-iot-broker)](https://crates.io/crates/sylvia-iot-broker)
[![Documentation](https://docs.rs/sylvia-iot-broker/badge.svg)](https://docs.rs/sylvia-iot-broker)
![CI](https://github.com/woofdogtw/sylvia-iot-core/actions/workflows/build-test.yaml/badge.svg)
[![Coverage](https://raw.githubusercontent.com/woofdogtw/sylvia-iot-core/gh-pages/docs/coverage/sylvia-iot-broker/badges/flat.svg)](https://woofdogtw.github.io/sylvia-iot-core/coverage/sylvia-iot-broker/)
[![Docker](https://img.shields.io/docker/v/woofdogtw/sylvia-iot-broker?label=docker&logo=docker)](https://hub.docker.com/r/woofdogtw/sylvia-iot-broker)
[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

# sylvia-iot-broker

The message broker module of the Sylvia-IoT platform.

This module provides:

- Unit management for each owner, including
    - Applications
    - Private networks
    - Devices
    - Device routes to applications
    - Private network routes to applications
- Public network management

# Documentation

- [HTTP APIs](doc/api.md)
- [Messages](doc/message.md)

# Mount sylvia-iot-broker in your axum App

You can simply mount sylvia-iot-broker into your axum App:

```rust
use std::{error::Error as StdError, net::SocketAddr};

use axum::Router;
use clap::Command;
use tokio::net::TcpListener;

use sylvia_iot_broker::{libs, routes};
use sylvia_iot_corelib::client_config;

#[tokio::main]
async fn main() -> Result<(), Box<dyn StdError>> {
    let mut args = Command::new("your-project-name");
    args = client_config::reg_args(args);
    args = libs::config::reg_args(args);
    let args = args.get_matches();

    let client_conf = client_config::read_args(&args);
    let conf = libs::config::read_args(&args);
    let broker_state = routes::new_state("/broker", &conf, &client_conf).await?;
    let app = Router::new().merge(routes::new_service(&broker_state));
    let listener = TcpListener::bind("0.0.0.0:1080").await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
```

Please see [`src/bin/sylvia-iot-broker.rs`](src/bin/sylvia-iot-broker.rs) to get the real world example.
