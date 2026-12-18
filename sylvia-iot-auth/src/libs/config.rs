//! Program configurations.

use std::{collections::HashMap, env};

use clap::{
    Arg, ArgMatches, Command,
    builder::{BoolValueParser, RangedU64ValueParser},
};
use serde::Deserialize;
use serde_json;

use sylvia_iot_corelib::constants::DbEngine;

/// Configuration file object.
#[derive(Default, Deserialize)]
pub struct Config {
    pub db: Option<Db>,
    #[serde(rename = "apiScopes")]
    pub api_scopes: Option<HashMap<String, Vec<String>>>,
    pub templates: Option<HashMap<String, String>>,
    #[serde(rename = "unverifiedUser")]
    pub unverified_user: Option<UnverifiedUser>,
    pub login: Option<Login>,
    /// Users can add or remove the `dev` role of themselves.
    #[serde(rename = "selfDev")]
    pub self_dev: Option<bool>,
    #[serde(rename = "signUp")]
    pub sign_up: Option<SignUp>,
    /// OpenID Connect providers with their IDs.
    pub oidc: Option<HashMap<String, OidcProvider>>,
}

/// Database configuration object.
#[derive(Default, Deserialize)]
pub struct Db {
    /// Select the model implementation.
    /// - `mongodb`: pure MongoDB.
    /// - `sqlite`: pure SQLite.
    pub engine: Option<String>,
    pub mongodb: Option<MongoDb>,
    pub sqlite: Option<Sqlite>,
}

/// MongoDB configuration object.
#[derive(Default, Deserialize)]
pub struct MongoDb {
    /// Use `mongodb://username:password@host:port` format.
    pub url: Option<String>,
    pub database: Option<String>,
    #[serde(rename = "poolSize")]
    pub pool_size: Option<u32>,
}

/// SQLite configuration object.
#[derive(Default, Deserialize)]
pub struct Sqlite {
    /// Use absolute/relative path.
    pub path: Option<String>,
}

/// Unverified user configuration object.
#[derive(Default, Deserialize)]
pub struct UnverifiedUser {
    /// Seconds to keep expired unverified users before deleting them.
    pub retention: Option<u64>,
    /// Seconds between checks of expired unverified users.
    pub interval: Option<u64>,
}

/// Login configuration object.
#[derive(Default, Deserialize)]
pub struct Login {
    /// IP addresses or CIDR networks of reverse proxies to trust `X-Forwarded-For`.
    #[serde(rename = "trustedProxies")]
    pub trusted_proxies: Option<Vec<String>>,
    /// Consecutive failures to lock an account. 0 disables the limit.
    #[serde(rename = "accountMaxFailures")]
    pub account_max_failures: Option<u32>,
    /// Maximum attempts of one IP address per minute. 0 disables the limit.
    #[serde(rename = "ipMaxAttempts")]
    pub ip_max_attempts: Option<u32>,
}

/// Sign-up configuration object.
#[derive(Default, Deserialize)]
pub struct SignUp {
    /// Users can create accounts by themselves on the sign-up page.
    pub enabled: Option<bool>,
    /// Creates verified users. Otherwise administrators or services verify the users.
    #[serde(rename = "autoVerify")]
    pub auto_verify: Option<bool>,
    /// Seconds before an unverified user expires.
    pub expires: Option<u64>,
    /// Maximum unverified users to accept sign-ups. 0 disables the limit.
    #[serde(rename = "maxPending")]
    pub max_pending: Option<u64>,
    /// Maximum sign-ups of one IP address per minute. 0 disables the limit.
    #[serde(rename = "ipMaxAttempts")]
    pub ip_max_attempts: Option<u32>,
    /// Maximum sign-ups of all IP addresses per minute. 0 disables the limit.
    #[serde(rename = "maxAttempts")]
    pub max_attempts: Option<u32>,
}

/// OpenID Connect provider configuration object.
#[derive(Clone, Default, Deserialize)]
pub struct OidcProvider {
    /// The provider name on the login page. Default is the provider ID.
    pub name: Option<String>,
    /// The issuer URL to discover endpoints.
    pub issuer: Option<String>,
    #[serde(rename = "clientId")]
    pub client_id: Option<String>,
    #[serde(rename = "clientSecret")]
    pub client_secret: Option<String>,
    /// The callback URL `{base}/oauth2/oidc/{provider}/callback` registered at the provider.
    #[serde(rename = "redirectUri")]
    pub redirect_uri: Option<String>,
    /// Creates users for new external accounts.
    #[serde(rename = "autoCreate")]
    pub auto_create: Option<bool>,
    /// Domains of verified emails to accept. Empty accepts all domains.
    #[serde(rename = "allowedDomains")]
    pub allowed_domains: Option<Vec<String>>,
}

pub const DEF_ENGINE: &'static str = DbEngine::SQLITE;
pub const DEF_MONGODB_URL: &'static str = "mongodb://localhost:27017";
pub const DEF_MONGODB_DB: &'static str = "auth";
pub const DEF_SQLITE_PATH: &'static str = "auth.db";
pub const DEF_UNVERIFIED_USER_RETENTION: u64 = 30 * 86400;
pub const DEF_UNVERIFIED_USER_INTERVAL: u64 = 3600;
pub const DEF_LOGIN_ACCOUNT_MAX_FAILURES: u32 = 5;
pub const DEF_LOGIN_IP_MAX_ATTEMPTS: u32 = 20;
pub const DEF_SIGN_UP_EXPIRES: u64 = 3600;
pub const DEF_SIGN_UP_MAX_PENDING: u64 = 1000;
pub const DEF_SIGN_UP_IP_MAX_ATTEMPTS: u32 = 5;
pub const DEF_SIGN_UP_MAX_ATTEMPTS: u32 = 60;

/// To register Clap arguments.
pub fn reg_args(cmd: Command) -> Command {
    cmd.arg(
        Arg::new("auth.db.engine")
            .long("auth.db.engine")
            .help("database engine")
            .num_args(1)
            .value_parser([DbEngine::MONGODB, DbEngine::SQLITE]),
    )
    .arg(
        Arg::new("auth.db.mongodb.url")
            .long("auth.db.mongodb.url")
            .help("MongoDB URL (scheme://[username][:password][@][host][:port]")
            .num_args(1),
    )
    .arg(
        Arg::new("auth.db.mongodb.database")
            .long("auth.db.mongodb.database")
            .help("database nane")
            .num_args(1),
    )
    .arg(
        Arg::new("auth.db.mongodb.poolsize")
            .long("auth.db.mongodb.poolsize")
            .help("connection pool size")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(1..=u32::MAX as u64)),
    )
    .arg(
        Arg::new("auth.db.sqlite.path")
            .long("auth.db.sqlite.path")
            .help("SQLite path")
            .num_args(1),
    )
    .arg(
        Arg::new("auth.api-scopes")
            .long("auth.api-scopes")
            .help("API scopes")
            .num_args(0..),
    )
    .arg(
        Arg::new("auth.templates")
            .long("auth.templates")
            .help("Template paths for pages")
            .num_args(0..),
    )
    .arg(
        Arg::new("auth.unverified-user.retention")
            .long("auth.unverified-user.retention")
            .help("seconds to keep expired unverified users before deleting them")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new()),
    )
    .arg(
        Arg::new("auth.unverified-user.interval")
            .long("auth.unverified-user.interval")
            .help("seconds between checks of expired unverified users")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(1..)),
    )
    .arg(
        Arg::new("auth.login.trusted-proxies")
            .long("auth.login.trusted-proxies")
            .help("trusted proxies (IP addresses or CIDR networks) in JSON array")
            .num_args(1),
    )
    .arg(
        Arg::new("auth.login.account-max-failures")
            .long("auth.login.account-max-failures")
            .help("consecutive failures to lock an account, 0 to disable")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(0..=u32::MAX as u64)),
    )
    .arg(
        Arg::new("auth.login.ip-max-attempts")
            .long("auth.login.ip-max-attempts")
            .help("maximum attempts of one IP address per minute, 0 to disable")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(0..=u32::MAX as u64)),
    )
    .arg(
        Arg::new("auth.self-dev")
            .long("auth.self-dev")
            .help("users can add or remove the dev role of themselves")
            .num_args(1)
            .value_parser(BoolValueParser::new()),
    )
    .arg(
        Arg::new("auth.sign-up.enabled")
            .long("auth.sign-up.enabled")
            .help("users can create accounts by themselves")
            .num_args(1)
            .value_parser(BoolValueParser::new()),
    )
    .arg(
        Arg::new("auth.sign-up.auto-verify")
            .long("auth.sign-up.auto-verify")
            .help("create verified users when signing up")
            .num_args(1)
            .value_parser(BoolValueParser::new()),
    )
    .arg(
        Arg::new("auth.sign-up.expires")
            .long("auth.sign-up.expires")
            .help("seconds before an unverified user expires")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(1..)),
    )
    .arg(
        Arg::new("auth.sign-up.max-pending")
            .long("auth.sign-up.max-pending")
            .help("maximum unverified users to accept sign-ups, 0 to disable")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new()),
    )
    .arg(
        Arg::new("auth.sign-up.ip-max-attempts")
            .long("auth.sign-up.ip-max-attempts")
            .help("maximum sign-ups of one IP address per minute, 0 to disable")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(0..=u32::MAX as u64)),
    )
    .arg(
        Arg::new("auth.sign-up.max-attempts")
            .long("auth.sign-up.max-attempts")
            .help("maximum sign-ups of all IP addresses per minute, 0 to disable")
            .num_args(1)
            .value_parser(RangedU64ValueParser::<u64>::new().range(0..=u32::MAX as u64)),
    )
    .arg(
        Arg::new("auth.oidc")
            .long("auth.oidc")
            .help("OpenID Connect providers in JSON object")
            .num_args(1),
    )
}

/// To read input arguments from command-line arguments and environment variables.
///
/// This function will call [`apply_default()`] to fill missing values so you do not need call it
/// again.
pub fn read_args(args: &ArgMatches) -> Config {
    apply_default(&Config {
        db: Some(Db {
            engine: match args.get_one::<String>("auth.db.engine") {
                None => match env::var("AUTH_DB_ENGINE") {
                    Err(_) => None,
                    Ok(v) => Some(v),
                },
                Some(v) => Some(v.clone()),
            },
            mongodb: Some(MongoDb {
                url: match args.get_one::<String>("auth.db.mongodb.url") {
                    None => match env::var("AUTH_DB_MONGODB_URL") {
                        Err(_) => None,
                        Ok(v) => Some(v),
                    },
                    Some(v) => Some(v.clone()),
                },
                database: match args.get_one::<String>("auth.db.mongodb.database") {
                    None => match env::var("AUTH_DB_MONGODB_DATABASE") {
                        Err(_) => None,
                        Ok(v) => Some(v),
                    },
                    Some(v) => Some(v.clone()),
                },
                pool_size: match args.get_one::<u64>("auth.db.mongodb.poolsize") {
                    None => match env::var("AUTH_DB_MONGODB_POOLSIZE") {
                        Err(_) => None,
                        Ok(v) => match v.parse::<u32>() {
                            Err(_) => None,
                            Ok(v) => Some(v),
                        },
                    },
                    Some(v) => Some(*v as u32),
                },
            }),
            sqlite: Some(Sqlite {
                path: match args.get_one::<String>("auth.db.sqlite.path") {
                    None => match env::var("AUTH_DB_SQLITE_PATH") {
                        Err(_) => None,
                        Ok(v) => Some(v),
                    },
                    Some(v) => Some(v.clone()),
                },
            }),
        }),
        api_scopes: match args.get_one::<String>("auth.api-scopes") {
            None => match env::var("AUTH_API_SCOPES") {
                Err(_) => None,
                Ok(v) => match v.len() {
                    0 => None,
                    _ => match serde_json::from_str::<HashMap<String, Vec<String>>>(v.as_str()) {
                        Err(_) => None,
                        Ok(v) => Some(v),
                    },
                },
            },
            Some(v) => match v.len() {
                0 => None,
                _ => match serde_json::from_str::<HashMap<String, Vec<String>>>(v.as_str()) {
                    Err(_) => None,
                    Ok(v) => Some(v),
                },
            },
        },
        templates: match args.get_one::<String>("auth.templates") {
            None => match env::var("AUTH_TEMPLATES") {
                Err(_) => None,
                Ok(v) => match v.len() {
                    0 => None,
                    _ => match serde_json::from_str::<HashMap<String, String>>(v.as_str()) {
                        Err(_) => None,
                        Ok(v) => Some(v),
                    },
                },
            },
            Some(v) => match serde_json::from_str::<HashMap<String, String>>(v.as_str()) {
                Err(_) => None,
                Ok(v) => Some(v),
            },
        },
        unverified_user: Some(UnverifiedUser {
            retention: match args.get_one::<u64>("auth.unverified-user.retention") {
                None => match env::var("AUTH_UNVERIFIED_USER_RETENTION") {
                    Err(_) => None,
                    Ok(v) => v.parse::<u64>().ok(),
                },
                Some(v) => Some(*v),
            },
            interval: match args.get_one::<u64>("auth.unverified-user.interval") {
                None => match env::var("AUTH_UNVERIFIED_USER_INTERVAL") {
                    Err(_) => None,
                    Ok(v) => v.parse::<u64>().ok(),
                },
                Some(v) => Some(*v),
            },
        }),
        login: Some(Login {
            trusted_proxies: match args.get_one::<String>("auth.login.trusted-proxies") {
                None => match env::var("AUTH_LOGIN_TRUSTED_PROXIES") {
                    Err(_) => None,
                    Ok(v) => serde_json::from_str::<Vec<String>>(v.as_str()).ok(),
                },
                Some(v) => serde_json::from_str::<Vec<String>>(v.as_str()).ok(),
            },
            account_max_failures: match args.get_one::<u64>("auth.login.account-max-failures") {
                None => match env::var("AUTH_LOGIN_ACCOUNT_MAX_FAILURES") {
                    Err(_) => None,
                    Ok(v) => v.parse::<u32>().ok(),
                },
                Some(v) => Some(*v as u32),
            },
            ip_max_attempts: match args.get_one::<u64>("auth.login.ip-max-attempts") {
                None => match env::var("AUTH_LOGIN_IP_MAX_ATTEMPTS") {
                    Err(_) => None,
                    Ok(v) => v.parse::<u32>().ok(),
                },
                Some(v) => Some(*v as u32),
            },
        }),
        self_dev: match args.get_one::<bool>("auth.self-dev") {
            None => match env::var("AUTH_SELF_DEV") {
                Err(_) => None,
                Ok(v) => v.parse::<bool>().ok(),
            },
            Some(v) => Some(*v),
        },
        sign_up: Some(SignUp {
            enabled: match args.get_one::<bool>("auth.sign-up.enabled") {
                None => match env::var("AUTH_SIGN_UP_ENABLED") {
                    Err(_) => None,
                    Ok(v) => v.parse::<bool>().ok(),
                },
                Some(v) => Some(*v),
            },
            auto_verify: match args.get_one::<bool>("auth.sign-up.auto-verify") {
                None => match env::var("AUTH_SIGN_UP_AUTO_VERIFY") {
                    Err(_) => None,
                    Ok(v) => v.parse::<bool>().ok(),
                },
                Some(v) => Some(*v),
            },
            expires: match args.get_one::<u64>("auth.sign-up.expires") {
                None => match env::var("AUTH_SIGN_UP_EXPIRES") {
                    Err(_) => None,
                    Ok(v) => v.parse::<u64>().ok(),
                },
                Some(v) => Some(*v),
            },
            max_pending: match args.get_one::<u64>("auth.sign-up.max-pending") {
                None => match env::var("AUTH_SIGN_UP_MAX_PENDING") {
                    Err(_) => None,
                    Ok(v) => v.parse::<u64>().ok(),
                },
                Some(v) => Some(*v),
            },
            ip_max_attempts: match args.get_one::<u64>("auth.sign-up.ip-max-attempts") {
                None => match env::var("AUTH_SIGN_UP_IP_MAX_ATTEMPTS") {
                    Err(_) => None,
                    Ok(v) => v.parse::<u32>().ok(),
                },
                Some(v) => Some(*v as u32),
            },
            max_attempts: match args.get_one::<u64>("auth.sign-up.max-attempts") {
                None => match env::var("AUTH_SIGN_UP_MAX_ATTEMPTS") {
                    Err(_) => None,
                    Ok(v) => v.parse::<u32>().ok(),
                },
                Some(v) => Some(*v as u32),
            },
        }),
        oidc: match args.get_one::<String>("auth.oidc") {
            None => match env::var("AUTH_OIDC") {
                Err(_) => None,
                Ok(v) => serde_json::from_str::<HashMap<String, OidcProvider>>(v.as_str()).ok(),
            },
            Some(v) => serde_json::from_str::<HashMap<String, OidcProvider>>(v.as_str()).ok(),
        },
    })
}

/// Fill missing configuration with default values.
pub fn apply_default(config: &Config) -> Config {
    Config {
        db: match config.db.as_ref() {
            None => Some(Db {
                engine: Some(DEF_ENGINE.to_string()),
                mongodb: Some(MongoDb {
                    url: Some(DEF_MONGODB_URL.to_string()),
                    database: Some(DEF_MONGODB_DB.to_string()),
                    pool_size: None,
                }),
                sqlite: Some(Sqlite {
                    path: Some(DEF_SQLITE_PATH.to_string()),
                }),
            }),
            Some(db) => Some(Db {
                engine: match db.engine.as_ref() {
                    None => Some(DEF_ENGINE.to_string()),
                    Some(engine) => match engine.as_str() {
                        DbEngine::MONGODB => Some(DbEngine::MONGODB.to_string()),
                        DbEngine::SQLITE => Some(DbEngine::SQLITE.to_string()),
                        _ => Some(DEF_ENGINE.to_string()),
                    },
                },
                mongodb: match db.mongodb.as_ref() {
                    None => Some(MongoDb {
                        url: Some(DEF_MONGODB_URL.to_string()),
                        database: Some(DEF_MONGODB_DB.to_string()),
                        pool_size: None,
                    }),
                    Some(mongodb) => Some(MongoDb {
                        url: match mongodb.url.as_ref() {
                            None => Some(DEF_MONGODB_URL.to_string()),
                            Some(url) => Some(url.to_string()),
                        },
                        database: match mongodb.database.as_ref() {
                            None => Some(DEF_MONGODB_DB.to_string()),
                            Some(database) => Some(database.to_string()),
                        },
                        pool_size: mongodb.pool_size,
                    }),
                },
                sqlite: match db.sqlite.as_ref() {
                    None => Some(Sqlite {
                        path: Some(DEF_SQLITE_PATH.to_string()),
                    }),
                    Some(sqlite) => Some(Sqlite {
                        path: match sqlite.path.as_ref() {
                            None => Some(DEF_SQLITE_PATH.to_string()),
                            Some(path) => Some(path.to_string()),
                        },
                    }),
                },
            }),
        },
        api_scopes: match config.api_scopes.as_ref() {
            None => Some(HashMap::new()),
            Some(scopes) => Some(scopes.clone()),
        },
        templates: match config.templates.as_ref() {
            None => Some(HashMap::new()),
            Some(templates) => Some(templates.clone()),
        },
        unverified_user: {
            let conf = config.unverified_user.as_ref();
            Some(UnverifiedUser {
                retention: Some(
                    conf.and_then(|c| c.retention)
                        .unwrap_or(DEF_UNVERIFIED_USER_RETENTION),
                ),
                interval: Some(match conf.and_then(|c| c.interval) {
                    None | Some(0) => DEF_UNVERIFIED_USER_INTERVAL,
                    Some(interval) => interval,
                }),
            })
        },
        login: {
            let conf = config.login.as_ref();
            Some(Login {
                trusted_proxies: Some(
                    conf.and_then(|c| c.trusted_proxies.clone())
                        .unwrap_or_default(),
                ),
                account_max_failures: Some(
                    conf.and_then(|c| c.account_max_failures)
                        .unwrap_or(DEF_LOGIN_ACCOUNT_MAX_FAILURES),
                ),
                ip_max_attempts: Some(
                    conf.and_then(|c| c.ip_max_attempts)
                        .unwrap_or(DEF_LOGIN_IP_MAX_ATTEMPTS),
                ),
            })
        },
        self_dev: Some(config.self_dev.unwrap_or(false)),
        sign_up: {
            let conf = config.sign_up.as_ref();
            Some(SignUp {
                enabled: Some(conf.and_then(|c| c.enabled).unwrap_or(false)),
                auto_verify: Some(conf.and_then(|c| c.auto_verify).unwrap_or(false)),
                expires: Some(match conf.and_then(|c| c.expires) {
                    None | Some(0) => DEF_SIGN_UP_EXPIRES,
                    Some(expires) => expires,
                }),
                max_pending: Some(
                    conf.and_then(|c| c.max_pending)
                        .unwrap_or(DEF_SIGN_UP_MAX_PENDING),
                ),
                ip_max_attempts: Some(
                    conf.and_then(|c| c.ip_max_attempts)
                        .unwrap_or(DEF_SIGN_UP_IP_MAX_ATTEMPTS),
                ),
                max_attempts: Some(
                    conf.and_then(|c| c.max_attempts)
                        .unwrap_or(DEF_SIGN_UP_MAX_ATTEMPTS),
                ),
            })
        },
        oidc: Some(match config.oidc.as_ref() {
            None => HashMap::new(),
            Some(providers) => providers
                .iter()
                .map(|(id, p)| {
                    let provider = OidcProvider {
                        name: Some(p.name.clone().unwrap_or(id.clone())),
                        auto_create: Some(p.auto_create.unwrap_or(true)),
                        allowed_domains: Some(p.allowed_domains.clone().unwrap_or_default()),
                        ..p.clone()
                    };
                    (id.clone(), provider)
                })
                .collect(),
        }),
    }
}
