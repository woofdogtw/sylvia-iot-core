use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use aws_lc_rs::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair},
};
use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing,
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use jiff::{SignedDuration, Timestamp};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use laboratory::{SpecContext, expect};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::{net::TcpListener, runtime::Runtime};
use tower::ServiceExt;
use url::Url;

use sylvia_iot_auth::{
    libs::config::{
        Config, Db as DbConfig, Login, MongoDb as MongoDbConfig, OidcProvider,
        Sqlite as SqliteConfig,
    },
    models::{
        oidc_state::OidcState,
        user::QueryCond as UserQueryCond,
        user_identity::{QueryCond as IdentityQueryCond, UserIdentity},
    },
    routes,
};
use sylvia_iot_corelib::constants::DbEngine;

use super::{super::libs::create_user, STATE, TestState, request};

/// The mock OpenID Connect provider.
#[derive(Clone)]
struct Mock {
    base: String,
    key: Arc<EcdsaKeyPair>,
    /// The PKCS #8 document of the key to sign ID tokens.
    pkcs8: Arc<Vec<u8>>,
    inner: Arc<Mutex<MockInner>>,
}

/// The mock state that tests change.
#[derive(Default)]
struct MockInner {
    /// The expected PKCE code challenge.
    challenge: String,
    /// The ID token of the token response.
    id_token: Option<String>,
    /// Replaces the token response with the status and the body.
    token_resp: Option<(StatusCode, String)>,
}

/// The result of a request: the status, the location header and the body.
struct Resp {
    status: StatusCode,
    location: Option<String>,
    body: String,
}

const CLIENT_ID: &'static str = "client";
const CLIENT_SECRET: &'static str = "secret";
/// The secret that needs form encoding, so `client_secret_post` is used.
const ENTRA_SECRET: &'static str = "secret~entra";
const TENANT_ID: &'static str = "11111111-2222-3333-4444-555555555555";
const KID: &'static str = "key1";
const LOGIN_PATH: &'static str = "/auth/oauth2/authorize?";
const ERR_FAILED: &'static str = "Failed to log in with the external account.";
const ERR_UNAVAILABLE: &'static str = "Failed to connect to the external account provider.";

/// Test the login flow with OpenID Connect providers.
pub fn oidc_login(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let query = login_query();

    // Disabled by default: no buttons and no routes.
    let resp = send(runtime, routes_state, "/auth/oauth2/login", &query, None)?;
    expect(resp.status).to_equal(StatusCode::OK)?;
    expect(resp.body.contains("/auth/oauth2/oidc/")).to_equal(false)?;
    let resp = send(
        runtime,
        routes_state,
        "/auth/oauth2/oidc/mock",
        &query,
        None,
    )?;
    expect(resp.status).to_equal(StatusCode::NOT_FOUND)?;

    let mock = start_mock(runtime)?;
    let oidc_state = new_oidc_state(runtime, state, &mock, 0)?;
    let resp = send(runtime, &oidc_state, "/auth/oauth2/login", &query, None)?;
    expect(resp.status).to_equal(StatusCode::OK)?;
    let link = format!("/auth/oauth2/oidc/mock?{}", query);
    expect(resp.body.contains(link.as_str())).to_equal(true)?;
    expect(resp.body.contains("Log in with Mock</a>")).to_equal(true)?;
    expect(resp.body.contains("/auth/oauth2/oidc/gmail?")).to_equal(true)?;

    // The redirection to the provider.
    let resp = send(runtime, &oidc_state, "/auth/oauth2/oidc/mock", &query, None)?;
    expect(resp.status).to_equal(StatusCode::FOUND)?;
    let url = match resp.location.as_deref().map(Url::parse) {
        Some(Ok(url)) => url,
        _ => return Err(format!("invalid location {:?}", resp.location)),
    };
    expect(url.path()).to_equal("/authorize")?;
    let params: HashMap<String, String> = url.query_pairs().into_owned().collect();
    expect(params.get("response_type").map(|v| v.as_str())).to_equal(Some("code"))?;
    expect(params.get("client_id").map(|v| v.as_str())).to_equal(Some(CLIENT_ID))?;
    expect(params.get("scope").map(|v| v.as_str())).to_equal(Some("openid email profile"))?;
    expect(params.get("code_challenge_method").map(|v| v.as_str())).to_equal(Some("S256"))?;
    expect(params.get("redirect_uri").cloned()).to_equal(Some(redirect_uri("mock")))?;

    // The first login creates a verified user without a password.
    let resp = login(runtime, &oidc_state, &mock, "mock", |nonce| {
        claims(
            &mock,
            nonce,
            "sub-new",
            Some("New.User@Example.com"),
            json!(true),
        )
    })?;
    expect_login(&resp)?;
    let user = get_user(runtime, &oidc_state, "new.user@example.com")?;
    expect(user.verified_at.is_some()).to_equal(true)?;
    expect(user.expired_at.is_none()).to_equal(true)?;
    expect(user.password.as_str()).to_equal("")?;
    expect(user.roles.is_empty()).to_equal(true)?;
    expect(user.name.as_str()).to_equal("OIDC User")?;
    let identity = match runtime.block_on(async {
        oidc_state
            .model
            .user_identity()
            .get("mock", "sub-new")
            .await
    }) {
        Err(e) => return Err(format!("get identity error: {}", e)),
        Ok(None) => return Err("no identity".to_string()),
        Ok(Some(identity)) => identity,
    };
    expect(identity.user_id.as_str()).to_equal(user.user_id.as_str())?;
    expect(identity.email.as_str()).to_equal("new.user@example.com")?;

    // The next login uses the binding even if the email changes, and accepts tokens without key
    // IDs and with `email_verified` strings.
    let resp = login(runtime, &oidc_state, &mock, "mock", |nonce| {
        let mut claims = claims(
            &mock,
            nonce,
            "sub-new",
            Some("other@example.com"),
            json!("true"),
        );
        claims["azp"] = json!(CLIENT_ID);
        sign(&mock, &claims, None)
    })?;
    expect_login(&resp)?;
    match runtime.block_on(async {
        let cond = UserQueryCond {
            user_id: None,
            account: Some("other@example.com"),
        };
        oidc_state.model.user().get(&cond).await
    }) {
        Err(e) => return Err(format!("get user error: {}", e)),
        Ok(user) => expect(user.is_none()).to_equal(true)?,
    }

    // The bound user cannot log in with the empty password.
    let form = [
        ("account", "new.user@example.com"),
        ("password", ""),
        ("state", query.trim_start_matches("state=")),
    ];
    let form = serde_urlencoded::to_string(&form).unwrap();
    let resp = send_post(runtime, &oidc_state, "/auth/oauth2/login", form)?;
    expect(resp.status).to_equal(StatusCode::BAD_REQUEST)?;

    // `autoCreate` off: bound users still log in.
    let binding = UserIdentity {
        provider: "manual".to_string(),
        subject: "sub-manual".to_string(),
        user_id: "user".to_string(),
        email: "user@example.com".to_string(),
        created_at: Timestamp::now(),
    };
    if let Err(e) = runtime.block_on(async { oidc_state.model.user_identity().add(&binding).await })
    {
        return Err(format!("add identity error: {}", e));
    }
    let resp = login(runtime, &oidc_state, &mock, "manual", |nonce| {
        claims(&mock, nonce, "sub-manual", None, json!(false))
    })?;
    expect_login(&resp)?;

    // Gmail only.
    let resp = login(runtime, &oidc_state, &mock, "gmail", |nonce| {
        claims(
            &mock,
            nonce,
            "sub-gmail",
            Some("someone@gmail.com"),
            json!(true),
        )
    })?;
    expect_login(&resp)?;

    // Multi-tenant Microsoft Entra ID with `xms_edov` and `client_secret_post`.
    let resp = login(runtime, &oidc_state, &mock, "entra", |nonce| {
        entra_claims(
            &mock,
            nonce,
            TENANT_ID,
            Some("Entra.User@Example.com"),
            json!("1"),
        )
    })?;
    expect_login(&resp)?;
    let user = get_user(runtime, &oidc_state, "entra.user@example.com")?;
    expect(user.verified_at.is_some()).to_equal(true)?;
    let resp = login(runtime, &oidc_state, &mock, "entra", |nonce| {
        entra_claims(&mock, nonce, TENANT_ID, None, json!(1))
    })?;
    expect_login(&resp)?;

    clean_users(
        runtime,
        &oidc_state,
        &[
            "new.user@example.com",
            "someone@gmail.com",
            "entra.user@example.com",
        ],
    )
}

/// Test errors of the login flow with OpenID Connect providers.
pub fn oidc_errors(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let query = login_query();

    let mock = start_mock(runtime)?;
    let oidc_state = new_oidc_state(runtime, state, &mock, 0)?;

    // Invalid requests.
    let resp = send(
        runtime,
        &oidc_state,
        "/auth/oauth2/oidc/unknown",
        &query,
        None,
    )?;
    expect(resp.status).to_equal(StatusCode::BAD_REQUEST)?;
    let resp = send(
        runtime,
        &oidc_state,
        "/auth/oauth2/oidc/mock",
        "state=",
        None,
    )?;
    expect(resp.status).to_equal(StatusCode::BAD_REQUEST)?;
    let path = "/auth/oauth2/oidc/mock/callback";
    let resp = send(runtime, &oidc_state, path, "code=code", None)?;
    expect(resp.status).to_equal(StatusCode::BAD_REQUEST)?;
    let resp = send(runtime, &oidc_state, path, "state=unknown&code=code", None)?;
    expect(resp.status).to_equal(StatusCode::BAD_REQUEST)?;

    // Unavailable providers.
    for provider in [
        "down",
        "missing",
        "badjson",
        "badauth",
        "badissuer",
        "badentra",
    ] {
        let path = format!("/auth/oauth2/oidc/{}", provider);
        let resp = send(runtime, &oidc_state, path.as_str(), &query, None)?;
        expect(resp.status).to_equal(StatusCode::SERVICE_UNAVAILABLE)?;
        expect(resp.body.contains(ERR_UNAVAILABLE)).to_equal(true)?;
    }

    // States are used only once, for the same provider and before expiration.
    let (state_id, _) = start(runtime, &oidc_state, &mock, "mock")?;
    let resp = callback(runtime, &oidc_state, "mock2", &state_id, "code")?;
    expect(resp.status).to_equal(StatusCode::BAD_REQUEST)?;
    let resp = callback(runtime, &oidc_state, "mock", &state_id, "code")?;
    expect(resp.status).to_equal(StatusCode::BAD_REQUEST)?;
    let login_state = login_state();
    let states = [
        ("expired", -1, "mock", login_state.as_str()),
        ("bad-login", 60, "mock", "client_id=unknown"),
        ("unknown", 60, "unknown", login_state.as_str()),
    ];
    for (state_id, expires, provider, login_state) in states {
        let item = OidcState {
            state_id: state_id.to_string(),
            expires_at: Timestamp::now() + SignedDuration::from_secs(expires),
            provider: provider.to_string(),
            nonce: "nonce".to_string(),
            code_verifier: "verifier".to_string(),
            login_state: login_state.to_string(),
        };
        if let Err(e) = runtime.block_on(async { oidc_state.model.oidc_state().add(&item).await }) {
            return Err(format!("add state error: {}", e));
        }
        let resp = callback(runtime, &oidc_state, provider, state_id, "code")?;
        expect(resp.status).to_equal(StatusCode::BAD_REQUEST)?;
    }

    // Provider errors.
    let (state_id, _) = start(runtime, &oidc_state, &mock, "mock")?;
    let resp = send(
        runtime,
        &oidc_state,
        "/auth/oauth2/oidc/mock/callback",
        format!("state={}&error=access_denied", state_id).as_str(),
        None,
    )?;
    expect_page(&resp, StatusCode::UNAUTHORIZED, ERR_FAILED)?;
    let (state_id, _) = start(runtime, &oidc_state, &mock, "mock")?;
    let resp = send(
        runtime,
        &oidc_state,
        "/auth/oauth2/oidc/mock/callback",
        format!("state={}", state_id).as_str(),
        None,
    )?;
    expect_page(&resp, StatusCode::BAD_REQUEST, ERR_FAILED)?;
    let (state_id, _) = start(runtime, &oidc_state, &mock, "mock")?;
    let resp = callback(runtime, &oidc_state, "mock", &state_id, "bad-code")?;
    expect_page(&resp, StatusCode::UNAUTHORIZED, ERR_FAILED)?;

    // Unexpected token responses.
    let token_resps = [
        (StatusCode::INTERNAL_SERVER_ERROR, "error"),
        (StatusCode::OK, "{"),
        (StatusCode::OK, "{\"access_token\":\"token\"}"),
    ];
    for (status, body) in token_resps {
        let (state_id, _) = start(runtime, &oidc_state, &mock, "mock")?;
        mock.inner.lock().unwrap().token_resp = Some((status, body.to_string()));
        let resp = callback(runtime, &oidc_state, "mock", &state_id, "code")?;
        mock.inner.lock().unwrap().token_resp = None;
        expect_page(&resp, StatusCode::SERVICE_UNAVAILABLE, ERR_UNAVAILABLE)?;
    }

    // Invalid ID tokens.
    let invalid: Vec<(&str, Box<dyn Fn(&str) -> String>)> = vec![
        (
            "nonce",
            Box::new(|_| {
                sign(
                    &mock,
                    &claims(&mock, "other", "sub", None, json!(false)),
                    Some(KID),
                )
            }),
        ),
        (
            "aud",
            Box::new(|nonce| {
                let mut c = claims(&mock, nonce, "sub", None, json!(false));
                c["aud"] = json!("other");
                sign(&mock, &c, Some(KID))
            }),
        ),
        (
            "iss",
            Box::new(|nonce| {
                let mut c = claims(&mock, nonce, "sub", None, json!(false));
                c["iss"] = json!("http://other.example");
                sign(&mock, &c, Some(KID))
            }),
        ),
        (
            "exp",
            Box::new(|nonce| {
                let mut c = claims(&mock, nonce, "sub", None, json!(false));
                c["exp"] = json!(Timestamp::now().as_second() - 3600);
                sign(&mock, &c, Some(KID))
            }),
        ),
        (
            "azp",
            Box::new(|nonce| {
                let mut c = claims(&mock, nonce, "sub", None, json!(false));
                c["azp"] = json!("other");
                sign(&mock, &c, Some(KID))
            }),
        ),
        (
            "kid",
            Box::new(|nonce| {
                sign(
                    &mock,
                    &claims(&mock, nonce, "sub", None, json!(false)),
                    Some("other"),
                )
            }),
        ),
        (
            "HS256",
            Box::new(|nonce| {
                let c = claims(&mock, nonce, "sub", None, json!(false));
                let key = EncodingKey::from_secret(CLIENT_SECRET.as_bytes()).unwrap();
                jsonwebtoken::encode(&Header::new(Algorithm::HS256), &c, &key).unwrap()
            }),
        ),
        ("header", Box::new(|_| "invalid".to_string())),
    ];
    for (name, id_token) in invalid.iter() {
        let resp = login(runtime, &oidc_state, &mock, "mock", |nonce| id_token(nonce))?;
        if resp.status != StatusCode::UNAUTHORIZED || !resp.body.contains(ERR_FAILED) {
            return Err(format!("invalid {} token status {}", name, resp.status));
        }
    }

    // Invalid ID tokens of the issuer template.
    let invalid: Vec<(&str, Box<dyn Fn(&str) -> Value>)> = vec![
        (
            "iss",
            Box::new(|nonce| {
                let mut c = entra_claims(&mock, nonce, TENANT_ID, None, json!(true));
                c["tid"] = json!("other");
                c
            }),
        ),
        (
            "tid",
            Box::new(|nonce| {
                let mut c = entra_claims(&mock, nonce, TENANT_ID, None, json!(true));
                c.as_object_mut().unwrap().remove("tid");
                c
            }),
        ),
        (
            "tid path",
            Box::new(|nonce| entra_claims(&mock, nonce, "a/b", None, json!(true))),
        ),
    ];
    for (name, claims) in invalid.iter() {
        let resp = login(runtime, &oidc_state, &mock, "entra", |nonce| claims(nonce))?;
        if resp.status != StatusCode::UNAUTHORIZED || !resp.body.contains(ERR_FAILED) {
            return Err(format!(
                "invalid entra {} token status {}",
                name, resp.status
            ));
        }
    }

    // Domains, emails and accounts.
    let resp = login(runtime, &oidc_state, &mock, "gmail", |nonce| {
        claims(
            &mock,
            nonce,
            "sub-domain",
            Some("someone@example.com"),
            json!(true),
        )
    })?;
    expect_page(
        &resp,
        StatusCode::FORBIDDEN,
        "The domain of the external account is not allowed.",
    )?;
    let resp = login(runtime, &oidc_state, &mock, "gmail", |nonce| {
        claims(
            &mock,
            nonce,
            "sub-domain",
            Some("someone@gmail.com"),
            json!(false),
        )
    })?;
    expect_page(
        &resp,
        StatusCode::FORBIDDEN,
        "The domain of the external account is not allowed.",
    )?;
    let resp = login(runtime, &oidc_state, &mock, "mock", |nonce| {
        claims(
            &mock,
            nonce,
            "sub-unverified",
            Some("unverified@example.com"),
            json!(false),
        )
    })?;
    expect_page(
        &resp,
        StatusCode::FORBIDDEN,
        "The external account has no verified email.",
    )?;
    let resp = login(runtime, &oidc_state, &mock, "entra", |nonce| {
        entra_claims(
            &mock,
            nonce,
            TENANT_ID,
            Some("unverified@example.com"),
            json!("0"),
        )
    })?;
    expect_page(
        &resp,
        StatusCode::FORBIDDEN,
        "The external account has no verified email.",
    )?;
    let now = Timestamp::now();
    let mut exist = create_user("exist@example.com", now, HashMap::new());
    exist.user_id = "exist".to_string();
    if let Err(e) = runtime.block_on(async { oidc_state.model.user().add(&exist).await }) {
        return Err(format!("add user error: {}", e));
    }
    let resp = login(runtime, &oidc_state, &mock, "mock", |nonce| {
        claims(
            &mock,
            nonce,
            "sub-exist",
            Some("exist@example.com"),
            json!(true),
        )
    })?;
    expect_page(
        &resp,
        StatusCode::BAD_REQUEST,
        "The account already exists. Please use another account.",
    )?;
    let resp = login(runtime, &oidc_state, &mock, "manual", |nonce| {
        claims(
            &mock,
            nonce,
            "sub-unknown",
            Some("unknown@example.com"),
            json!(true),
        )
    })?;
    expect_page(
        &resp,
        StatusCode::FORBIDDEN,
        "The external account is not registered.",
    )?;
    let binding = UserIdentity {
        provider: "mock".to_string(),
        subject: "sub-ghost".to_string(),
        user_id: "ghost".to_string(),
        email: "ghost@example.com".to_string(),
        created_at: now,
    };
    if let Err(e) = runtime.block_on(async { oidc_state.model.user_identity().add(&binding).await })
    {
        return Err(format!("add identity error: {}", e));
    }
    let resp = login(runtime, &oidc_state, &mock, "mock", |nonce| {
        claims(
            &mock,
            nonce,
            "sub-ghost",
            Some("ghost@example.com"),
            json!(true),
        )
    })?;
    expect_page(
        &resp,
        StatusCode::FORBIDDEN,
        "The account is not available.",
    )?;

    // Limits of redirections for each IP address.
    let limit_state = new_oidc_state(runtime, state, &mock, 1)?;
    let path = "/auth/oauth2/oidc/mock";
    let resp = send(runtime, &limit_state, path, &query, Some("10.0.0.1:1234"))?;
    expect(resp.status).to_equal(StatusCode::FOUND)?;
    let resp = send(runtime, &limit_state, path, &query, Some("10.0.0.1:1234"))?;
    expect_page(&resp, StatusCode::TOO_MANY_REQUESTS, "Too many attempts")?;
    let resp = send(runtime, &limit_state, path, &query, Some("10.0.0.2:1234"))?;
    expect(resp.status).to_equal(StatusCode::FOUND)?;

    if let Err(e) = runtime.block_on(async {
        let cond = IdentityQueryCond::default();
        oidc_state.model.user_identity().del(&cond).await
    }) {
        return Err(format!("delete identities error: {}", e));
    }
    clean_users(runtime, &oidc_state, &["exist@example.com"])
}

/// Returns the query of the login state of the public client.
fn login_query() -> String {
    serde_urlencoded::to_string(&[("state", login_state().as_str())]).unwrap()
}

fn login_state() -> String {
    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    serde_urlencoded::to_string(&params).unwrap()
}

fn redirect_uri(provider: &str) -> String {
    format!("http://localhost/auth/oauth2/oidc/{}/callback", provider)
}

/// To create the route state with providers of the mock.
fn new_oidc_state(
    runtime: &Runtime,
    state: &TestState,
    mock: &Mock,
    ip_max_attempts: u32,
) -> Result<routes::State, String> {
    let provider = |name: &str, issuer: &str| OidcProvider {
        name: Some(name.to_string()),
        issuer: Some(issuer.to_string()),
        client_id: Some(CLIENT_ID.to_string()),
        client_secret: Some(CLIENT_SECRET.to_string()),
        ..Default::default()
    };
    let mut providers = HashMap::new();
    for (id, mut p) in [
        ("mock", provider("Mock", mock.base.as_str())),
        ("mock2", provider("Mock 2", mock.base.as_str())),
        ("gmail", provider("Gmail", mock.base.as_str())),
        ("manual", provider("Manual", mock.base.as_str())),
        ("down", provider("Down", "http://127.0.0.1:1")),
        (
            "missing",
            provider("Missing", format!("{}/missing", mock.base).as_str()),
        ),
        (
            "badjson",
            provider("Bad JSON", format!("{}/badjson", mock.base).as_str()),
        ),
        (
            "badauth",
            provider("Bad auth", format!("{}/badauth", mock.base).as_str()),
        ),
        (
            "badissuer",
            provider("Bad", format!("{}/bad", mock.base).as_str()),
        ),
        (
            "entra",
            provider(
                "Entra",
                format!("{}/entra/organizations", mock.base).as_str(),
            ),
        ),
        (
            "badentra",
            provider(
                "Bad Entra",
                format!("{}/badentra/organizations", mock.base).as_str(),
            ),
        ),
    ] {
        p.redirect_uri = Some(redirect_uri(id));
        match id {
            "gmail" => p.allowed_domains = Some(vec!["GMAIL.com".to_string()]),
            "manual" => p.auto_create = Some(false),
            "entra" => p.client_secret = Some(ENTRA_SECRET.to_string()),
            _ => (),
        }
        providers.insert(id.to_string(), p);
    }

    let mut sqlite_path = std::env::temp_dir();
    sqlite_path.push(crate::TEST_SQLITE_PATH);
    let conf = Config {
        db: Some(DbConfig {
            engine: Some(match state.mongodb.is_some() {
                false => DbEngine::SQLITE.to_string(),
                true => DbEngine::MONGODB.to_string(),
            }),
            mongodb: Some(MongoDbConfig {
                url: Some(crate::TEST_MONGODB_URL.to_string()),
                database: Some(crate::TEST_MONGODB_DB.to_string()),
                pool_size: None,
            }),
            sqlite: Some(SqliteConfig {
                path: Some(sqlite_path.to_str().unwrap().to_string()),
            }),
        }),
        login: Some(Login {
            ip_max_attempts: Some(ip_max_attempts),
            ..Default::default()
        }),
        oidc: Some(providers),
        ..Default::default()
    };
    match runtime.block_on(async { routes::new_state("/auth", &conf).await }) {
        Err(e) => Err(format!("create route state error: {}", e)),
        Ok(state) => Ok(state),
    }
}

/// To start the mock provider.
fn start_mock(runtime: &Runtime) -> Result<Mock, String> {
    let rng = SystemRandom::new();
    let pkcs8 = match EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng) {
        Err(e) => return Err(format!("generate key error: {}", e)),
        Ok(pkcs8) => pkcs8,
    };
    let key = match EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref()) {
        Err(e) => return Err(format!("load key error: {}", e)),
        Ok(key) => key,
    };
    let listener = match runtime.block_on(async { TcpListener::bind("127.0.0.1:0").await }) {
        Err(e) => return Err(format!("bind error: {}", e)),
        Ok(listener) => listener,
    };
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mock = Mock {
        base,
        key: Arc::new(key),
        pkcs8: Arc::new(pkcs8.as_ref().to_vec()),
        inner: Arc::new(Mutex::new(MockInner::default())),
    };
    let app = Router::new()
        .route(
            "/.well-known/openid-configuration",
            routing::get(mock_discovery),
        )
        .route(
            "/bad/.well-known/openid-configuration",
            routing::get(mock_bad_discovery),
        )
        .route(
            "/badjson/.well-known/openid-configuration",
            routing::get(|| async { "{" }),
        )
        .route(
            "/badauth/.well-known/openid-configuration",
            routing::get(mock_badauth_discovery),
        )
        .route(
            "/entra/organizations/.well-known/openid-configuration",
            routing::get(mock_entra_discovery),
        )
        .route(
            "/badentra/organizations/.well-known/openid-configuration",
            routing::get(mock_entra_discovery),
        )
        .route("/jwks", routing::get(mock_jwks))
        .route("/token", routing::post(mock_token))
        .with_state(mock.clone());
    runtime.spawn(async move { axum::serve(listener, app).await });
    Ok(mock)
}

async fn mock_discovery(State(mock): State<Mock>) -> impl IntoResponse {
    Json(json!({
        "issuer": mock.base,
        "authorization_endpoint": format!("{}/authorize", mock.base),
        "token_endpoint": format!("{}/token", mock.base),
        "jwks_uri": format!("{}/jwks", mock.base),
        "id_token_signing_alg_values_supported": ["ES256"],
    }))
}

async fn mock_bad_discovery(State(mock): State<Mock>) -> impl IntoResponse {
    Json(json!({
        "issuer": "http://other.example",
        "authorization_endpoint": format!("{}/authorize", mock.base),
        "token_endpoint": format!("{}/token", mock.base),
        "jwks_uri": format!("{}/jwks", mock.base),
    }))
}

async fn mock_badauth_discovery(State(mock): State<Mock>) -> impl IntoResponse {
    Json(json!({
        "issuer": format!("{}/badauth", mock.base),
        "authorization_endpoint": "not a url",
        "token_endpoint": format!("{}/token", mock.base),
        "jwks_uri": format!("{}/jwks", mock.base),
    }))
}

/// Multi-tenant Microsoft Entra ID: the issuer template and `client_secret_post`.
async fn mock_entra_discovery(State(mock): State<Mock>) -> impl IntoResponse {
    Json(json!({
        "issuer": format!("{}/entra/{{tenantid}}", mock.base),
        "authorization_endpoint": format!("{}/authorize", mock.base),
        "token_endpoint": format!("{}/token", mock.base),
        "jwks_uri": format!("{}/jwks", mock.base),
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post"],
    }))
}

async fn mock_jwks(State(mock): State<Mock>) -> impl IntoResponse {
    let public = mock.key.public_key().as_ref();
    Json(json!({
        "keys": [{
            "kty": "EC",
            "crv": "P-256",
            "alg": "ES256",
            "use": "sig",
            "kid": KID,
            "x": URL_SAFE_NO_PAD.encode(&public[1..33]),
            "y": URL_SAFE_NO_PAD.encode(&public[33..65]),
        }]
    }))
}

async fn mock_token(State(mock): State<Mock>, headers: HeaderMap, body: String) -> Response {
    let inner = mock.inner.lock().unwrap();
    if let Some((status, body)) = inner.token_resp.as_ref() {
        return (*status, body.clone()).into_response();
    }
    let form: HashMap<String, String> = serde_urlencoded::from_str(&body).unwrap_or_default();
    let auth = format!(
        "Basic {}",
        STANDARD.encode(format!("{}:{}", CLIENT_ID, CLIENT_SECRET))
    );
    let challenge = form
        .get("code_verifier")
        .map(|v| URL_SAFE_NO_PAD.encode(Sha256::digest(v.as_bytes())));
    let basic = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        == Some(auth.as_str());
    let post = !headers.contains_key(header::AUTHORIZATION)
        && form.get("client_id").map(|v| v.as_str()) == Some(CLIENT_ID)
        && form.get("client_secret").map(|v| v.as_str()) == Some(ENTRA_SECRET);
    let valid = (basic || post)
        && form.get("grant_type").map(|v| v.as_str()) == Some("authorization_code")
        && form.get("code").map(|v| v.as_str()) == Some("code")
        && form
            .get("redirect_uri")
            .is_some_and(|v| v.starts_with("http://localhost/auth/oauth2/oidc/"))
        && challenge.as_deref() == Some(inner.challenge.as_str());
    if !valid {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant", "error_description": "invalid code"})),
        )
            .into_response();
    }
    let mut resp = json!({"access_token": "token", "token_type": "Bearer"});
    if let Some(id_token) = inner.id_token.as_ref() {
        resp["id_token"] = json!(id_token);
    }
    Json(resp).into_response()
}

/// Returns ID token claims.
fn claims(mock: &Mock, nonce: &str, sub: &str, email: Option<&str>, verified: Value) -> Value {
    let now = Timestamp::now().as_second();
    let mut claims = json!({
        "iss": mock.base,
        "aud": CLIENT_ID,
        "sub": sub,
        "iat": now,
        "exp": now + 300,
        "nonce": nonce,
        "name": "OIDC User",
        "email_verified": verified,
    });
    if let Some(email) = email {
        claims["email"] = json!(email);
    }
    claims
}

/// Returns ID token claims of Microsoft Entra ID without `email_verified`.
fn entra_claims(mock: &Mock, nonce: &str, tid: &str, email: Option<&str>, edov: Value) -> Value {
    let mut claims = claims(mock, nonce, "sub-entra", email, json!(false));
    let claims_map = claims.as_object_mut().unwrap();
    claims_map.remove("email_verified");
    claims_map.insert(
        "iss".to_string(),
        json!(format!("{}/entra/{}", mock.base, tid)),
    );
    claims_map.insert("tid".to_string(), json!(tid));
    claims_map.insert("xms_edov".to_string(), edov);
    claims
}

/// Signs the claims with ES256.
fn sign(mock: &Mock, claims: &Value, kid: Option<&str>) -> String {
    let mut header = Header::new(Algorithm::ES256);
    header.kid = kid.map(|kid| kid.to_string());
    let key = EncodingKey::from_ec_der(mock.pkcs8.as_slice());
    jsonwebtoken::encode(&header, claims, &key).unwrap()
}

/// To start the login flow. Returns the state and the nonce, and sets the expected challenge.
fn start(
    runtime: &Runtime,
    state: &routes::State,
    mock: &Mock,
    provider: &str,
) -> Result<(String, String), String> {
    let path = format!("/auth/oauth2/oidc/{}", provider);
    let resp = send(runtime, state, path.as_str(), login_query().as_str(), None)?;
    let url = match (resp.status, resp.location.as_deref().map(Url::parse)) {
        (StatusCode::FOUND, Some(Ok(url))) => url,
        _ => {
            return Err(format!(
                "start {} status {} {}",
                provider, resp.status, resp.body
            ));
        }
    };
    let params: HashMap<String, String> = url.query_pairs().into_owned().collect();
    // The mock checks the code challenge of the last flow.
    if let Some(challenge) = params.get("code_challenge") {
        mock.inner.lock().unwrap().challenge = challenge.clone();
    }
    match (params.get("state"), params.get("nonce")) {
        (Some(state_id), Some(nonce)) => Ok((state_id.clone(), nonce.clone())),
        _ => Err("no state or nonce".to_string()),
    }
}

/// To run the login flow with the ID token from the nonce.
fn login<F, T>(
    runtime: &Runtime,
    state: &routes::State,
    mock: &Mock,
    provider: &str,
    id_token: F,
) -> Result<Resp, String>
where
    F: Fn(&str) -> T,
    T: Into<TokenOrClaims>,
{
    let (state_id, nonce) = start(runtime, state, mock, provider)?;
    let token = match id_token(nonce.as_str()).into() {
        TokenOrClaims::Token(token) => token,
        TokenOrClaims::Claims(claims) => sign(mock, &claims, Some(KID)),
    };
    mock.inner.lock().unwrap().id_token = Some(token);
    callback(runtime, state, provider, &state_id, "code")
}

/// The ID token or the claims to sign.
enum TokenOrClaims {
    Token(String),
    Claims(Value),
}

impl From<String> for TokenOrClaims {
    fn from(token: String) -> Self {
        TokenOrClaims::Token(token)
    }
}

impl From<Value> for TokenOrClaims {
    fn from(claims: Value) -> Self {
        TokenOrClaims::Claims(claims)
    }
}

fn callback(
    runtime: &Runtime,
    state: &routes::State,
    provider: &str,
    state_id: &str,
    code: &str,
) -> Result<Resp, String> {
    let path = format!("/auth/oauth2/oidc/{}/callback", provider);
    let query = serde_urlencoded::to_string(&[("state", state_id), ("code", code)]).unwrap();
    send(runtime, state, path.as_str(), query.as_str(), None)
}

fn send(
    runtime: &Runtime,
    state: &routes::State,
    path: &str,
    query: &str,
    peer: Option<&str>,
) -> Result<Resp, String> {
    let mut builder = Request::builder()
        .method(Method::GET)
        .uri(format!("{}?{}", path, query));
    if let Some(peer) = peer {
        builder = builder.extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    }
    let req = match builder.body(Body::empty()) {
        Err(e) => return Err(format!("build request error: {}", e)),
        Ok(req) => req,
    };
    read(runtime, state, req)
}

fn send_post(
    runtime: &Runtime,
    state: &routes::State,
    path: &str,
    form: String,
) -> Result<Resp, String> {
    let req = match Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(form))
    {
        Err(e) => return Err(format!("build request error: {}", e)),
        Ok(req) => req,
    };
    read(runtime, state, req)
}

fn read(runtime: &Runtime, state: &routes::State, req: Request) -> Result<Resp, String> {
    let app = Router::new().merge(routes::new_service(state));
    runtime.block_on(async {
        let resp = match app.oneshot(req).await {
            Err(e) => return Err(format!("request error: {}", e)),
            Ok(resp) => resp,
        };
        let status = resp.status();
        let location = resp
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_string());
        match axum::body::to_bytes(resp.into_body(), usize::MAX).await {
            Err(e) => Err(format!("read body error: {}", e)),
            Ok(body) => Ok(Resp {
                status,
                location,
                body: String::from_utf8_lossy(&body).to_string(),
            }),
        }
    })
}

/// To check that the login succeeds and redirects to the grant page.
fn expect_login(resp: &Resp) -> Result<(), String> {
    match resp.location.as_deref() {
        Some(location)
            if resp.status == StatusCode::FOUND
                && location.starts_with(LOGIN_PATH)
                && location.contains("&session_id=") =>
        {
            Ok(())
        }
        _ => Err(format!(
            "login status {} location {:?} body {}",
            resp.status, resp.location, resp.body
        )),
    }
}

/// To check the login page with the error.
fn expect_page(resp: &Resp, status: StatusCode, error: &str) -> Result<(), String> {
    match resp.status == status && resp.body.contains(error) {
        false => Err(format!(
            "expect {} {}, got {} {}",
            status, error, resp.status, resp.body
        )),
        true => Ok(()),
    }
}

fn get_user(
    runtime: &Runtime,
    state: &routes::State,
    account: &str,
) -> Result<sylvia_iot_auth::models::user::User, String> {
    let cond = UserQueryCond {
        user_id: None,
        account: Some(account),
    };
    match runtime.block_on(async { state.model.user().get(&cond).await }) {
        Err(e) => Err(format!("get user error: {}", e)),
        Ok(None) => Err(format!("user {} not found", account)),
        Ok(Some(user)) => Ok(user),
    }
}

/// To delete users with their identities.
fn clean_users(runtime: &Runtime, state: &routes::State, accounts: &[&str]) -> Result<(), String> {
    for account in accounts {
        let user = get_user(runtime, state, account)?;
        if let Err(e) = runtime.block_on(async {
            let cond = IdentityQueryCond {
                user_id: Some(user.user_id.as_str()),
                ..Default::default()
            };
            state.model.user_identity().del(&cond).await?;
            state.model.user().del(user.user_id.as_str()).await
        }) {
            return Err(format!("delete user {} error: {}", account, e));
        }
    }
    Ok(())
}
