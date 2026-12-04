[![crates.io](https://img.shields.io/crates/v/sylvia-iot-auth)](https://crates.io/crates/sylvia-iot-auth)
[![Documentation](https://docs.rs/sylvia-iot-auth/badge.svg)](https://docs.rs/sylvia-iot-auth)
![CI](https://github.com/woofdogtw/sylvia-iot-core/actions/workflows/build-test.yaml/badge.svg)
[![Coverage](https://raw.githubusercontent.com/woofdogtw/sylvia-iot-core/gh-pages/docs/coverage/sylvia-iot-auth/badges/flat.svg)](https://woofdogtw.github.io/sylvia-iot-core/coverage/sylvia-iot-auth/)
[![Docker](https://img.shields.io/docker/v/woofdogtw/sylvia-iot-auth?label=docker&logo=docker)](https://hub.docker.com/r/woofdogtw/sylvia-iot-auth)
[![License](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

# sylvia-iot-auth

The authentication/authorization module of the Sylvia-IoT platform.

This module provides:

- OAuth2 authorization that supports the following grant flows:
    - Authorization code
    - Client credentials
- User management.
- Client management.

# Documentation

- [HTTP APIs](doc/api.md)

# Mount sylvia-iot-auth in your axum App

You can simply mount sylvia-iot-auth into your axum App:

```rust
use std::{error::Error as StdError, net::SocketAddr};

use axum::Router;
use clap::Command;
use tokio::net::TcpListener;

use sylvia_iot_auth::{libs, routes};

#[tokio::main]
async fn main() -> Result<(), Box<dyn StdError>> {
    let mut args = Command::new("your-project-name");
    args = libs::config::reg_args(args);
    let args = args.get_matches();

    let conf = libs::config::read_args(&args);
    let auth_state = routes::new_state("/auth", &conf).await?;
    let app = Router::new().merge(routes::new_service(&auth_state));
    let listener = TcpListener::bind("0.0.0.0:1080").await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
```

Please see [`src/bin/sylvia-iot-auth.rs`](src/bin/sylvia-iot-auth.rs) to get the real world example.
