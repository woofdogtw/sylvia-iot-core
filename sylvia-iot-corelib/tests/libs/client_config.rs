use std::{env, fs, sync::Arc, time::Duration};

use clap::Command;
use laboratory::{SpecContext, expect};
use rustls::{
    ServerConfig, SupportedProtocolVersion,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    runtime::Runtime,
    time,
};
use tokio_rustls::TlsAcceptor;

use sylvia_iot_corelib::client_config::{self, Config};

use super::set_env_var;
use crate::TestState;

const CERT_DIR: &'static str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../.github/workflows/files/certs"
);

/// Test [`client_config::reg_args`].
pub fn reg_args(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    client_config::reg_args(Command::new("test"));
    Ok(())
}

/// Test [`client_config::read_args`].
pub fn read_args(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    // Default.
    let args = client_config::reg_args(Command::new("test")).get_matches_from(vec!["test"]);
    let conf = client_config::read_args(&args);
    expect(conf.connect_timeout).to_equal(Some(client_config::DEF_CONNECT_TIMEOUT))?;
    expect(conf.read_timeout).to_equal(Some(client_config::DEF_READ_TIMEOUT))?;
    expect(conf.cacert_file).to_equal(None)?;
    expect(conf.insecure).to_equal(Some(client_config::DEF_INSECURE))?;

    // Modified default by command-line arguments.
    let args = vec![
        "test",
        "--client.connecttimeout",
        "1001",
        "--client.readtimeout",
        "2001",
        "--client.cacertfile",
        "cacert1",
        "--client.insecure",
        "true",
    ];
    let args = client_config::reg_args(Command::new("test")).get_matches_from(args);
    let conf = client_config::read_args(&args);
    expect(conf.connect_timeout).to_equal(Some(1001))?;
    expect(conf.read_timeout).to_equal(Some(2001))?;
    expect(conf.cacert_file).to_equal(Some("cacert1".to_string()))?;
    expect(conf.insecure).to_equal(Some(true))?;

    // Clear command-line arguments.
    let args = client_config::reg_args(Command::new("test")).get_matches_from(vec!["test"]);

    // Modified default by environment variables.
    set_env_var("CLIENT_CONNECT_TIMEOUT", "1002");
    set_env_var("CLIENT_READ_TIMEOUT", "2002");
    set_env_var("CLIENT_CACERT_FILE", "cacert2");
    set_env_var("CLIENT_INSECURE", "true");
    let conf = client_config::read_args(&args);
    expect(conf.connect_timeout).to_equal(Some(1002))?;
    expect(conf.read_timeout).to_equal(Some(2002))?;
    expect(conf.cacert_file).to_equal(Some("cacert2".to_string()))?;
    expect(conf.insecure).to_equal(Some(true))?;

    // Invalid environment variables.
    set_env_var("CLIENT_CONNECT_TIMEOUT", "a");
    set_env_var("CLIENT_READ_TIMEOUT", "b");
    set_env_var("CLIENT_INSECURE", "c");
    let conf = client_config::read_args(&args);
    expect(conf.connect_timeout).to_equal(Some(client_config::DEF_CONNECT_TIMEOUT))?;
    expect(conf.read_timeout).to_equal(Some(client_config::DEF_READ_TIMEOUT))?;
    expect(conf.insecure).to_equal(Some(client_config::DEF_INSECURE))?;

    // Test command-line arguments overwrite environment variables.
    let args = vec![
        "test",
        "--client.connecttimeout",
        "1003",
        "--client.readtimeout",
        "2003",
        "--client.cacertfile",
        "cacert3",
        "--client.insecure",
        "false",
    ];
    let args = client_config::reg_args(Command::new("test")).get_matches_from(args);
    set_env_var("CLIENT_CONNECT_TIMEOUT", "1004");
    set_env_var("CLIENT_READ_TIMEOUT", "2004");
    set_env_var("CLIENT_CACERT_FILE", "cacert4");
    set_env_var("CLIENT_INSECURE", "true");
    let conf = client_config::read_args(&args);
    expect(conf.connect_timeout).to_equal(Some(1003))?;
    expect(conf.read_timeout).to_equal(Some(2003))?;
    expect(conf.cacert_file).to_equal(Some("cacert3".to_string()))?;
    expect(conf.insecure).to_equal(Some(false))?;

    unsafe {
        env::remove_var("CLIENT_CONNECT_TIMEOUT");
        env::remove_var("CLIENT_READ_TIMEOUT");
        env::remove_var("CLIENT_CACERT_FILE");
        env::remove_var("CLIENT_INSECURE");
    }
    Ok(())
}

/// Test [`client_config::apply_default`].
pub fn apply_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conf = client_config::apply_default(&Config::default());
    expect(conf.connect_timeout).to_equal(Some(client_config::DEF_CONNECT_TIMEOUT))?;
    expect(conf.read_timeout).to_equal(Some(client_config::DEF_READ_TIMEOUT))?;
    expect(conf.cacert_file).to_equal(None)?;
    expect(conf.insecure).to_equal(Some(client_config::DEF_INSECURE))?;

    let conf = Config {
        connect_timeout: Some(0),
        read_timeout: Some(0),
        ..Default::default()
    };
    let conf = client_config::apply_default(&conf);
    expect(conf.connect_timeout).to_equal(Some(client_config::DEF_CONNECT_TIMEOUT))?;
    expect(conf.read_timeout).to_equal(Some(client_config::DEF_READ_TIMEOUT))?;

    let conf = Config {
        connect_timeout: Some(1001),
        read_timeout: Some(2001),
        cacert_file: Some("cacert".to_string()),
        insecure: Some(true),
    };
    let conf = client_config::apply_default(&conf);
    expect(conf.connect_timeout).to_equal(Some(1001))?;
    expect(conf.read_timeout).to_equal(Some(2001))?;
    expect(conf.cacert_file).to_equal(Some("cacert".to_string()))?;
    expect(conf.insecure).to_equal(Some(true))
}

/// Test [`client_config::tls_config`].
pub fn tls_config(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conf = Config::default();
    expect(client_config::tls_config(&conf)?.is_none()).to_equal(true)?;

    let conf = Config {
        insecure: Some(true),
        ..Default::default()
    };
    expect(client_config::tls_config(&conf)?.is_some()).to_equal(true)?;

    let conf = Config {
        cacert_file: Some(format!("{}/ca.crt", CERT_DIR)),
        ..Default::default()
    };
    expect(client_config::tls_config(&conf)?.is_some()).to_equal(true)?;

    let conf = Config {
        cacert_file: Some(format!("{}/not-exist.crt", CERT_DIR)),
        ..Default::default()
    };
    expect(client_config::tls_config(&conf).is_err()).to_equal(true)?;

    // A PEM file without certificates.
    let conf = Config {
        cacert_file: Some(format!("{}/server.key", CERT_DIR)),
        ..Default::default()
    };
    expect(client_config::tls_config(&conf).is_err()).to_equal(true)?;

    // An invalid PEM and an invalid certificate.
    for content in ["@@@@", "AAAA"] {
        let path = env::temp_dir().join("sylvia-iot-corelib-invalid.crt");
        let content = format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            content
        );
        fs::write(&path, content).map_err(|e| e.to_string())?;
        let conf = Config {
            cacert_file: Some(path.to_string_lossy().to_string()),
            ..Default::default()
        };
        let result = client_config::tls_config(&conf);
        let _ = fs::remove_file(&path);
        expect(result.is_err()).to_equal(true)?;
    }
    Ok(())
}

/// Test [`client_config::http_client`] with HTTPS.
pub fn http_client_tls(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let runtime = Runtime::new().unwrap();
    runtime.block_on(async {
        let port = start_tls_server(false).await?;
        let localhost = format!("https://localhost:{}", port);
        let mismatch = format!("https://127.0.0.2:{}", port);

        // The default configuration does not trust the test CA.
        let conf = client_config::apply_default(&Config::default());
        let client = client_config::http_client(&conf, None)?;
        expect(client.get(localhost.as_str()).send().await.is_err()).to_equal(true)?;

        // Trust the test CA.
        let conf = client_config::apply_default(&Config {
            cacert_file: Some(format!("{}/ca.crt", CERT_DIR)),
            ..Default::default()
        });
        let tls = client_config::tls_config(&conf)?;
        let client = client_config::http_client(&conf, tls.as_deref())?;
        let resp = client.get(localhost.as_str()).send().await;
        expect(resp.map_err(|e| e.to_string())?.status().as_u16()).to_equal(200)?;
        expect(client.get(mismatch.as_str()).send().await.is_err()).to_equal(true)?;

        // Skip verification.
        let conf = client_config::apply_default(&Config {
            insecure: Some(true),
            ..Default::default()
        });
        let tls = client_config::tls_config(&conf)?;
        let client = client_config::http_client(&conf, tls.as_deref())?;
        let resp = client.get(localhost.as_str()).send().await;
        expect(resp.map_err(|e| e.to_string())?.status().as_u16()).to_equal(200)?;
        let resp = client.get(mismatch.as_str()).send().await;
        expect(resp.map_err(|e| e.to_string())?.status().as_u16()).to_equal(200)?;

        // Skip verification with TLS 1.2.
        let port = start_tls_server(true).await?;
        let resp = client
            .get(format!("https://localhost:{}", port))
            .send()
            .await;
        expect(resp.map_err(|e| e.to_string())?.status().as_u16()).to_equal(200)
    })
}

/// Test [`client_config::http_client`] with the read timeout.
pub fn http_client_timeout(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let runtime = Runtime::new().unwrap();
    runtime.block_on(async {
        // A server that accepts connections without responses.
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        tokio::spawn(async move {
            let mut conns = vec![];
            while let Ok((conn, _)) = listener.accept().await {
                conns.push(conn);
            }
        });

        let conf = client_config::apply_default(&Config {
            read_timeout: Some(500),
            ..Default::default()
        });
        let client = client_config::http_client(&conf, None)?;
        let url = format!("http://127.0.0.1:{}", port);
        let result = time::timeout(Duration::from_secs(5), client.get(url).send()).await;
        match result {
            Err(_) => Err("read timeout is not triggered".to_string()),
            Ok(Ok(_)) => Err("unexpected response".to_string()),
            Ok(Err(e)) => expect(e.is_timeout()).to_equal(true),
        }
    })
}

/// To start a HTTPS server with the test certificate that always responds `200 OK`. Returns the
/// port. Use `tls12_only` to accept TLS 1.2 only.
async fn start_tls_server(tls12_only: bool) -> Result<u16, String> {
    let certs = CertificateDer::pem_file_iter(format!("{}/server.crt", CERT_DIR))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let key = PrivateKeyDer::from_pem_file(format!("{}/server.key", CERT_DIR))
        .map_err(|e| e.to_string())?;
    let versions: &[&SupportedProtocolVersion] = match tls12_only {
        false => rustls::DEFAULT_VERSIONS,
        true => &[&rustls::version::TLS12],
    };
    let config = ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(versions)
    .map_err(|e| e.to_string())?
    .with_no_client_auth()
    .with_single_cert(certs, key)
    .map_err(|e| e.to_string())?;
    let acceptor = TlsAcceptor::from(Arc::new(config));

    // Bind all addresses to accept both 127.0.0.1 and 127.0.0.2.
    let listener = TcpListener::bind("0.0.0.0:0")
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    tokio::spawn(async move {
        while let Ok((conn, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let mut stream = match acceptor.accept(conn).await {
                    Err(_) => return,
                    Ok(stream) => stream,
                };
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Ok(port)
}
