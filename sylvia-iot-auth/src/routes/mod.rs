use std::{collections::HashMap, error::Error as StdError, sync::Arc, time::Duration};

use axum::Router;

use sylvia_iot_corelib::{client_config, constants::DbEngine};

use crate::{
    libs::{
        client,
        config::{self, Config},
        limiter::{LoginLimiter, SignUpLimiter},
        oidc::Provider as OidcProvider,
        user,
    },
    models::{self, ConnOptions, Model, MongoDbOptions, SqliteOptions},
};

pub mod oauth2;
pub mod telemetry;
mod v1;

/// The resources used by this service.
#[derive(Clone)]
pub struct State {
    /// The scope root path for the service.
    ///
    /// For example `/auth`, the APIs are
    /// - `http://host:port/auth/oauth2/xxx`
    /// - `http://host:port/auth/api/v1/user/xxx`
    /// - `http://host:port/auth/api/v1/client/xxx`
    pub scope_path: &'static str,
    /// The scopes for accessing APIs.
    pub api_scopes: HashMap<String, Vec<String>>,
    /// Jinja2 templates.
    pub templates: HashMap<String, String>,
    /// The database model.
    pub model: Arc<dyn Model>,
    /// The login attempt limiter.
    pub login_limiter: Arc<LoginLimiter>,
    /// Users can add or remove the `dev` role of themselves.
    pub self_dev: bool,
    /// The sign-up options. `None` disables sign-up.
    pub sign_up: Option<SignUpOptions>,
    /// The OpenID Connect options. `None` disables logging in with external accounts.
    pub oidc: Option<OidcOptions>,
}

/// The sign-up options.
#[derive(Clone)]
pub struct SignUpOptions {
    /// Creates verified users. Otherwise administrators or services verify the users.
    pub auto_verify: bool,
    /// The time before an unverified user expires.
    pub expires: Duration,
    /// Maximum unverified users to accept sign-ups. 0 disables the limit.
    pub max_pending: u64,
    /// The sign-up limiter.
    pub limiter: Arc<SignUpLimiter>,
}

/// The OpenID Connect options.
#[derive(Clone)]
pub struct OidcOptions {
    /// The providers sorted by their IDs.
    pub providers: Vec<Arc<OidcProvider>>,
    /// The limiter of redirections to providers for each IP address.
    pub limiter: Arc<SignUpLimiter>,
}

/// The sylvia-iot module specific error codes in addition to standard
/// [`sylvia_iot_corelib::err::ErrResp`].
pub struct ErrReq;

impl ErrReq {
    pub const USER_EXIST: (u16, &'static str) = (400, "err_auth_user_exist");
    pub const USER_NOT_EXIST: (u16, &'static str) = (400, "err_auth_user_not_exist");
}

/// To create resources for the service and start the task to delete expired unverified users.
pub async fn new_state(
    scope_path: &'static str,
    conf: &Config,
) -> Result<State, Box<dyn StdError>> {
    let conf = config::apply_default(conf);
    let db_opts = match conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str() {
        DbEngine::MONGODB => {
            let conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
            ConnOptions::MongoDB(MongoDbOptions {
                url: conf.url.as_ref().unwrap().to_string(),
                db: conf.database.as_ref().unwrap().to_string(),
                pool_size: conf.pool_size,
            })
        }
        _ => {
            let conf = conf.db.as_ref().unwrap().sqlite.as_ref().unwrap();
            ConnOptions::Sqlite(SqliteOptions {
                path: conf.path.as_ref().unwrap().to_string(),
            })
        }
    };
    let model = models::new(&db_opts).await?;
    client::spawn_hash_secrets(model.clone());
    let login = conf.login.as_ref().unwrap();
    let login_limiter = LoginLimiter::new(
        login.trusted_proxies.as_ref().unwrap(),
        login.account_max_failures.unwrap(),
        login.ip_max_attempts.unwrap(),
    )?;
    let sign_up = conf.sign_up.as_ref().unwrap();
    let sign_up = match sign_up.enabled.unwrap() {
        false => None,
        true => Some(SignUpOptions {
            auto_verify: sign_up.auto_verify.unwrap(),
            expires: Duration::from_secs(sign_up.expires.unwrap()),
            max_pending: sign_up.max_pending.unwrap(),
            limiter: Arc::new(SignUpLimiter::new(
                sign_up.ip_max_attempts.unwrap(),
                sign_up.max_attempts.unwrap(),
            )),
        }),
    };
    let oidc_conf = conf.oidc.as_ref().unwrap();
    let oidc = match oidc_conf.is_empty() {
        true => None,
        false => {
            let client = client_config::http_client(&Default::default(), None)?;
            let mut providers = vec![];
            for (id, provider) in oidc_conf.iter() {
                providers.push(Arc::new(OidcProvider::new(
                    id.as_str(),
                    provider,
                    client.clone(),
                )?));
            }
            providers.sort_by(|a, b| a.id().cmp(b.id()));
            Some(OidcOptions {
                providers,
                limiter: Arc::new(SignUpLimiter::new(login.ip_max_attempts.unwrap(), 0)),
            })
        }
    };
    let unverified_user = conf.unverified_user.as_ref().unwrap();
    user::spawn_cleanup(
        model.clone(),
        Duration::from_secs(unverified_user.retention.unwrap()),
        Duration::from_secs(unverified_user.interval.unwrap()),
    );
    Ok(State {
        scope_path: match scope_path.len() {
            0 => "/",
            _ => scope_path,
        },
        api_scopes: conf.api_scopes.as_ref().unwrap().clone(),
        templates: conf.templates.as_ref().unwrap().clone(),
        model,
        login_limiter: Arc::new(login_limiter),
        self_dev: conf.self_dev.unwrap(),
        sign_up,
        oidc,
    })
}

/// To register service URIs in the specified root path.
pub fn new_service(state: &State) -> Router {
    Router::new().nest(
        &state.scope_path,
        Router::new()
            .nest("/oauth2", oauth2::new_service(state))
            .merge(v1::auth::new_service("/api/v1/auth", state))
            .merge(v1::user::new_service("/api/v1/user", state))
            .merge(v1::client::new_service("/api/v1/client", state)),
    )
}
