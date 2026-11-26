//! The top level configuration `client` for HTTP and message queue clients.

use std::{env, sync::Arc, time::Duration};

use clap::{
    Arg, ArgMatches, Command,
    builder::{BoolValueParser, RangedU64ValueParser},
};
use rustls::{
    ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{self, CryptoProvider, aws_lc_rs},
    pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject},
};
use serde::Deserialize;

/// Client configuration object.
#[derive(Default, Deserialize)]
pub struct Config {
    /// Connection timeout in milliseconds.
    ///
    /// Default is `10000`.
    #[serde(rename = "connectTimeout")]
    pub connect_timeout: Option<u64>,
    /// Idle timeout in milliseconds between two reads.
    ///
    /// Default is `30000`.
    #[serde(rename = "readTimeout")]
    pub read_timeout: Option<u64>,
    /// CA certificate file path (PEM) that is trusted in addition to the system CA certificates.
    #[serde(rename = "cacertFile")]
    pub cacert_file: Option<String>,
    /// To skip server certificate verification. **For development and testing only**.
    ///
    /// Default is `false`.
    pub insecure: Option<bool>,
}

/// The verifier that accepts all server certificates.
#[derive(Debug)]
struct InsecureVerifier(Arc<CryptoProvider>);

pub const DEF_CONNECT_TIMEOUT: u64 = 10000;
pub const DEF_READ_TIMEOUT: u64 = 30000;
pub const DEF_INSECURE: bool = false;

/// To register Clap arguments.
pub fn reg_args(cmd: Command) -> Command {
    cmd.arg(
        Arg::new("client.connecttimeout")
            .long("client.connecttimeout")
            .help("Client connection timeout in milliseconds")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(1..)),
    )
    .arg(
        Arg::new("client.readtimeout")
            .long("client.readtimeout")
            .help("Client idle timeout in milliseconds between two reads")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(1..)),
    )
    .arg(
        Arg::new("client.cacertfile")
            .long("client.cacertfile")
            .help("Client CA certificate file that is trusted in addition to the system CA")
            .num_args(1),
    )
    .arg(
        Arg::new("client.insecure")
            .long("client.insecure")
            .help("Skip server certificate verification (for development and testing only)")
            .num_args(1)
            .value_parser(BoolValueParser::new()),
    )
}

/// To read input arguments from command-line arguments and environment variables.
///
/// This function will call [`apply_default()`] to fill missing values so you do not need call it
/// again.
pub fn read_args(args: &ArgMatches) -> Config {
    apply_default(&Config {
        connect_timeout: match args.get_one::<u64>("client.connecttimeout") {
            None => match env::var("CLIENT_CONNECT_TIMEOUT") {
                Err(_) => None,
                Ok(v) => v.parse::<u64>().ok(),
            },
            Some(v) => Some(*v),
        },
        read_timeout: match args.get_one::<u64>("client.readtimeout") {
            None => match env::var("CLIENT_READ_TIMEOUT") {
                Err(_) => None,
                Ok(v) => v.parse::<u64>().ok(),
            },
            Some(v) => Some(*v),
        },
        cacert_file: match args.get_one::<String>("client.cacertfile") {
            None => match env::var("CLIENT_CACERT_FILE") {
                Err(_) => None,
                Ok(v) => Some(v),
            },
            Some(v) => Some(v.clone()),
        },
        insecure: match args.get_one::<bool>("client.insecure") {
            None => match env::var("CLIENT_INSECURE") {
                Err(_) => None,
                Ok(v) => v.parse::<bool>().ok(),
            },
            Some(v) => Some(*v),
        },
    })
}

/// Fill missing configuration with default values.
pub fn apply_default(config: &Config) -> Config {
    Config {
        connect_timeout: match config.connect_timeout {
            None | Some(0) => Some(DEF_CONNECT_TIMEOUT),
            Some(v) => Some(v),
        },
        read_timeout: match config.read_timeout {
            None | Some(0) => Some(DEF_READ_TIMEOUT),
            Some(v) => Some(v),
        },
        cacert_file: config.cacert_file.clone(),
        insecure: Some(config.insecure.unwrap_or(DEF_INSECURE)),
    }
}

/// To build the TLS configuration. Returns `None` to use the default configuration of each client
/// when neither `cacert_file` nor `insecure` is set.
pub fn tls_config(config: &Config) -> Result<Option<Arc<ClientConfig>>, String> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;

    if config.insecure.unwrap_or(DEF_INSECURE) {
        let config = builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(InsecureVerifier(provider)))
            .with_no_client_auth();
        return Ok(Some(Arc::new(config)));
    }

    let cacert_file = match config.cacert_file.as_ref() {
        None => return Ok(None),
        Some(file) => file,
    };
    let mut roots = RootCertStore::empty();
    let _ = roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    let certs = CertificateDer::pem_file_iter(cacert_file)
        .map_err(|e| format!("read {} error: {}", cacert_file, e))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("parse {} error: {}", cacert_file, e))?;
    if certs.is_empty() {
        return Err(format!("no certificate in {}", cacert_file));
    }
    for cert in certs {
        roots
            .add(cert)
            .map_err(|e| format!("add {} error: {}", cacert_file, e))?;
    }
    let config = builder.with_root_certificates(roots).with_no_client_auth();
    Ok(Some(Arc::new(config)))
}

/// To build the HTTP client with timeouts and the TLS configuration from [`tls_config()`].
pub fn http_client(
    config: &Config,
    tls_config: Option<&ClientConfig>,
) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(
            config.connect_timeout.unwrap_or(DEF_CONNECT_TIMEOUT),
        ))
        .read_timeout(Duration::from_millis(
            config.read_timeout.unwrap_or(DEF_READ_TIMEOUT),
        ));
    if let Some(tls_config) = tls_config {
        builder = builder.tls_backend_preconfigured(tls_config.clone());
    }
    builder.build().map_err(|e| e.to_string())
}

impl ServerCertVerifier for InsecureVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
