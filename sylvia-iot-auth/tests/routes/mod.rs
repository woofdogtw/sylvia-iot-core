use std::{collections::HashMap, env, fs, sync::Arc, time::Duration};

use axum::http::header;
use axum_test::TestResponse;
use laboratory::{SpecContext, Suite, describe, expect};
use url::Url;

use sylvia_iot_auth::{
    libs::{
        config::{self, Config},
        limiter::{LoginLimiter, SignUpLimiter},
        oidc::Provider as OidcProvider,
    },
    models::{self, ConnOptions, SqliteOptions, client::QueryCond as ClientQueryCond},
    routes,
};
use sylvia_iot_corelib::{constants::DbEngine, strings};

use crate::TestState;

mod libs;
pub mod oauth2;
pub mod v1;

use libs::{create_client, new_state};

pub const STATE: &'static str = "routes";

pub fn suite() -> Suite<TestState> {
    describe("routes", |context| {
        context.it("new_state", fn_new_state);
        context.it("new_state hashes client secrets", fn_new_state_hash_secrets);
        context.it("new_service", fn_new_service);
        context.it("new_service with API scopes", fn_api_scopes);
        context.before_all(|state| {
            state.insert(STATE, new_state(None));
        });
        context.after_all(|_state| {
            remove_sqlite(config::DEF_SQLITE_PATH);
            let mut path = std::env::temp_dir();
            path.push(config::DEF_SQLITE_PATH);
            remove_sqlite(path.to_str().unwrap());
            let mut path = std::env::temp_dir();
            path.push(crate::TEST_SQLITE_PATH);
            remove_sqlite(path.to_str().unwrap());
        });
    })
}

fn read_location(resp: &TestResponse) -> Result<Url, String> {
    let location = match resp.headers().get(header::LOCATION) {
        None => return Err("no location header".to_string()),
        Some(location) => match location.to_str() {
            Err(e) => return Err(format!("location to_str() error: {}", e)),
            Ok(location) => location,
        },
    };
    match Url::parse(location) {
        Err(e) => match e {
            url::ParseError::RelativeUrlWithoutBase => {
                let url_with_base = format!("http://localhost{}", location);
                match Url::parse(url_with_base.as_str()) {
                    Err(e) => return Err(format!("parse url with base error: {}", e)),
                    Ok(url) => return Ok(url),
                }
            }
            _ => return Err(format!("parse url error: {}", e)),
        },
        Ok(url) => return Ok(url),
    }
}

fn remove_sqlite(path: &str) {
    if let Err(e) = std::fs::remove_file(path) {
        println!("remove file {} error: {}", path, e);
    }
    let file = format!("{}-shm", path);
    if let Err(e) = std::fs::remove_file(file.as_str()) {
        println!("remove file {} error: {}", file.as_str(), e);
    }
    let file = format!("{}-wal", path);
    if let Err(e) = std::fs::remove_file(file.as_str()) {
        println!("remove file {} error: {}", file.as_str(), e);
    }
}

fn fn_new_state(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let conf = Config {
        ..Default::default()
    };
    let state = match runtime.block_on(async { routes::new_state("scope", &conf).await }) {
        Err(e) => return Err(format!("default config error: {}", e)),
        Ok(state) => match runtime.block_on(async { state.model.close().await }) {
            Err(e) => return Err(format!("disconnect default model error: {}", e)),
            Ok(_) => state,
        },
    };
    expect(state.scope_path).to_equal("scope")?;

    let conf = Config {
        db: Some(config::Db {
            engine: Some(DbEngine::MONGODB.to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let state = match runtime.block_on(async { routes::new_state("scope", &conf).await }) {
        Err(e) => return Err(format!("mongodb config error: {}", e)),
        Ok(state) => match runtime.block_on(async { state.model.close().await }) {
            Err(e) => return Err(format!("disconnect mongodb model error: {}", e)),
            Ok(_) => state,
        },
    };
    expect(state.scope_path).to_equal("scope")?;

    let conf = Config {
        db: Some(config::Db {
            engine: Some(DbEngine::SQLITE.to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let state = match runtime.block_on(async { routes::new_state("scope", &conf).await }) {
        Err(e) => return Err(format!("sqlite config error: {}", e)),
        Ok(state) => match runtime.block_on(async { state.model.close().await }) {
            Err(e) => return Err(format!("disconnect sqlite model error: {}", e)),
            Ok(_) => state,
        },
    };
    expect(state.scope_path).to_equal("scope")?;
    expect(state.self_dev).to_equal(false)?;
    expect(state.sign_up.is_none()).to_equal(true)?;

    let conf = Config {
        db: Some(config::Db {
            engine: Some(DbEngine::SQLITE.to_string()),
            ..Default::default()
        }),
        self_dev: Some(true),
        sign_up: Some(config::SignUp {
            enabled: Some(true),
            auto_verify: Some(true),
            expires: Some(10),
            max_pending: Some(20),
            ..Default::default()
        }),
        ..Default::default()
    };
    let state = match runtime.block_on(async { routes::new_state("scope", &conf).await }) {
        Err(e) => return Err(format!("sign-up config error: {}", e)),
        Ok(state) => match runtime.block_on(async { state.model.close().await }) {
            Err(e) => return Err(format!("disconnect sign-up model error: {}", e)),
            Ok(_) => state,
        },
    };
    expect(state.self_dev).to_equal(true)?;
    let sign_up = match state.sign_up.as_ref() {
        None => return Err("sign-up should be enabled".to_string()),
        Some(sign_up) => sign_up,
    };
    expect(sign_up.auto_verify).to_equal(true)?;
    expect(sign_up.expires).to_equal(Duration::from_secs(10))?;
    expect(sign_up.max_pending).to_equal(20)?;
    expect(state.oidc.is_none()).to_equal(true)?;

    // OpenID Connect providers are sorted by their IDs.
    let provider = config::OidcProvider {
        issuer: Some("https://accounts.google.com".to_string()),
        client_id: Some("client".to_string()),
        client_secret: Some("secret".to_string()),
        redirect_uri: Some("https://localhost/auth/oauth2/oidc/id/callback".to_string()),
        ..Default::default()
    };
    let mut providers = HashMap::new();
    providers.insert("z-provider".to_string(), provider.clone());
    providers.insert(
        "a-provider".to_string(),
        config::OidcProvider {
            name: Some("A".to_string()),
            auto_create: Some(false),
            ..provider.clone()
        },
    );
    let conf = Config {
        db: Some(config::Db {
            engine: Some(DbEngine::SQLITE.to_string()),
            ..Default::default()
        }),
        oidc: Some(providers),
        ..Default::default()
    };
    let state = match runtime.block_on(async { routes::new_state("scope", &conf).await }) {
        Err(e) => return Err(format!("OIDC config error: {}", e)),
        Ok(state) => match runtime.block_on(async { state.model.close().await }) {
            Err(e) => return Err(format!("disconnect OIDC model error: {}", e)),
            Ok(_) => state,
        },
    };
    let oidc = match state.oidc.as_ref() {
        None => return Err("OIDC should be enabled".to_string()),
        Some(oidc) => oidc,
    };
    let providers: Vec<(&str, &str, bool)> = oidc
        .providers
        .iter()
        .map(|p| (p.id(), p.name(), p.auto_create()))
        .collect();
    expect(providers).to_equal(vec![
        ("a-provider", "A", false),
        ("z-provider", "z-provider", true),
    ])?;

    // Invalid providers.
    let invalid = vec![
        ("Upper", provider.clone()),
        ("", provider.clone()),
        (
            "issuer",
            config::OidcProvider {
                issuer: None,
                ..provider.clone()
            },
        ),
        (
            "issuer-url",
            config::OidcProvider {
                issuer: Some("issuer".to_string()),
                ..provider.clone()
            },
        ),
        (
            "client-id",
            config::OidcProvider {
                client_id: Some("".to_string()),
                ..provider.clone()
            },
        ),
        (
            "client-secret",
            config::OidcProvider {
                client_secret: None,
                ..provider.clone()
            },
        ),
        (
            "redirect-uri",
            config::OidcProvider {
                redirect_uri: None,
                ..provider.clone()
            },
        ),
        (
            "redirect-uri-url",
            config::OidcProvider {
                redirect_uri: Some("callback".to_string()),
                ..provider.clone()
            },
        ),
    ];
    for (id, provider) in invalid {
        let mut providers = HashMap::new();
        providers.insert(id.to_string(), provider);
        let conf = Config {
            db: Some(config::Db {
                engine: Some(DbEngine::SQLITE.to_string()),
                ..Default::default()
            }),
            oidc: Some(providers),
            ..Default::default()
        };
        if let Ok(state) = runtime.block_on(async { routes::new_state("scope", &conf).await }) {
            let _ = runtime.block_on(async { state.model.close().await });
            return Err(format!("OIDC provider {} should be invalid", id));
        }
    }

    let conf = Config {
        db: Some(config::Db {
            engine: Some("test".to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let state = match runtime.block_on(async { routes::new_state("", &conf).await }) {
        Err(e) => return Err(format!("test config error: {}", e)),
        Ok(state) => match runtime.block_on(async { state.model.close().await }) {
            Err(e) => return Err(format!("disconnect test model error: {}", e)),
            Ok(_) => state,
        },
    };
    expect(state.scope_path).to_equal("/")
}

fn fn_new_state_hash_secrets(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let conf = Config {
        db: Some(config::Db {
            engine: Some(DbEngine::SQLITE.to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };
    // More plaintext secrets than one batch (100).
    let mut plain_ids = vec!["secret-plain".to_string()];
    plain_ids.extend((0..100).map(|i| format!("secret-plain-{:03}", i)));
    let hashed = strings::secret_hash("hashed");
    let mut clients: Vec<_> = plain_ids
        .iter()
        .map(|client_id| create_client(client_id, "user", Some("plain".to_string())))
        .collect();
    clients.push(create_client("secret-hashed", "user", Some(hashed.clone())));
    clients.push(create_client("secret-none", "user", None));
    match runtime.block_on(async {
        let state = routes::new_state("scope", &conf).await?;
        let cond = ClientQueryCond {
            user_id: Some("user"),
            ..Default::default()
        };
        state.model.client().del(&cond).await?;
        for client in clients.iter() {
            state.model.client().add(client).await?;
        }
        state.model.close().await
    }) {
        Err(e) => return Err(format!("add clients error: {}", e)),
        Ok(_) => (),
    }

    let state = match runtime.block_on(async { routes::new_state("scope", &conf).await }) {
        Err(e) => return Err(format!("new state error: {}", e)),
        Ok(state) => state,
    };
    // Wait for the background task to hash the plaintext secrets.
    let plain_hash = Some(strings::secret_hash("plain"));
    let mut plain_secrets = vec![];
    for _ in 0..50 {
        plain_secrets.clear();
        for client_id in plain_ids.iter() {
            let cond = ClientQueryCond {
                client_id: Some(client_id.as_str()),
                ..Default::default()
            };
            match runtime.block_on(async { state.model.client().get(&cond).await }) {
                Err(e) => return Err(format!("get client {} error: {}", client_id, e)),
                Ok(client) => plain_secrets.push(client.and_then(|c| c.client_secret)),
            }
        }
        if plain_secrets.iter().all(|secret| *secret == plain_hash) {
            break;
        }
        runtime.block_on(async { tokio::time::sleep(Duration::from_millis(100)).await });
    }
    let mut secrets = vec![];
    for client_id in ["secret-hashed", "secret-none"] {
        let cond = ClientQueryCond {
            client_id: Some(client_id),
            ..Default::default()
        };
        match runtime.block_on(async { state.model.client().get(&cond).await }) {
            Err(e) => return Err(format!("get client {} error: {}", client_id, e)),
            Ok(None) => return Err(format!("client {} not found", client_id)),
            Ok(Some(client)) => secrets.push(client.client_secret),
        }
    }
    if let Err(e) = runtime.block_on(async {
        let cond = ClientQueryCond {
            user_id: Some("user"),
            ..Default::default()
        };
        state.model.client().del(&cond).await?;
        state.model.close().await
    }) {
        return Err(format!("delete clients error: {}", e));
    }
    expect(plain_secrets.len()).to_equal(plain_ids.len())?;
    expect(plain_secrets.iter().all(|secret| *secret == plain_hash)).to_equal(true)?;
    expect(secrets[0].clone()).to_equal(Some(hashed))?;
    expect(secrets[1].clone()).to_equal(None)
}

fn fn_new_service(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let model = match runtime.block_on(async {
        let mut path = std::env::temp_dir();
        path.push(crate::TEST_SQLITE_PATH);
        let opts = ConnOptions::Sqlite(SqliteOptions {
            path: path.to_str().unwrap().to_string(),
        });
        models::new(&opts).await
    }) {
        Err(e) => return Err(format!("new model error: {}", e)),
        Ok(model) => model,
    };

    let _ = routes::new_service(&routes::State {
        scope_path: "/test",
        api_scopes: HashMap::new(),
        templates: HashMap::new(),
        model: model.clone(),
        login_limiter: Arc::new(LoginLimiter::new(&[], 5, 20).unwrap()),
        self_dev: false,
        sign_up: None,
        oidc: None,
    });
    if let Err(e) = runtime.block_on(async { model.close().await }) {
        return Err(format!("close model error: {}", e));
    }
    Ok(())
}

fn fn_api_scopes(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let model = match runtime.block_on(async {
        let mut path = std::env::temp_dir();
        path.push(crate::TEST_SQLITE_PATH);
        let opts = ConnOptions::Sqlite(SqliteOptions {
            path: path.to_str().unwrap().to_string(),
        });
        models::new(&opts).await
    }) {
        Err(e) => return Err(format!("new model error: {}", e)),
        Ok(model) => model,
    };

    let mut api_scopes: HashMap<String, Vec<String>> = HashMap::new();
    api_scopes.insert("auth.tokeninfo.get".to_string(), vec![]);
    api_scopes.insert("auth.logout.post".to_string(), vec![]);
    api_scopes.insert("user.get".to_string(), vec![]);
    api_scopes.insert("user.patch".to_string(), vec![]);
    api_scopes.insert("user.post.admin".to_string(), vec![]);
    api_scopes.insert("user.get.admin".to_string(), vec![]);
    api_scopes.insert("user.patch.admin".to_string(), vec![]);
    api_scopes.insert("user.delete.admin".to_string(), vec![]);
    api_scopes.insert("client.post".to_string(), vec![]);
    api_scopes.insert("client.get".to_string(), vec![]);
    api_scopes.insert("client.patch".to_string(), vec![]);
    api_scopes.insert("client.delete".to_string(), vec![]);
    api_scopes.insert("client.delete.user".to_string(), vec![]);

    let template_path = env::temp_dir().join("path");
    if let Err(_) = fs::write(template_path.as_path(), "<html></html>") {
        return Err("cannot write template".to_string());
    }
    let mut templates: HashMap<String, String> = HashMap::new();
    templates.insert(
        "login".to_string(),
        template_path.to_str().unwrap().to_string(),
    );
    templates.insert(
        "grant".to_string(),
        template_path.to_str().unwrap().to_string(),
    );
    templates.insert(
        "signup".to_string(),
        template_path.to_str().unwrap().to_string(),
    );

    let _ = routes::new_service(&routes::State {
        scope_path: "/test",
        api_scopes,
        templates,
        model: model.clone(),
        login_limiter: Arc::new(LoginLimiter::new(&[], 5, 20).unwrap()),
        self_dev: true,
        sign_up: Some(routes::SignUpOptions {
            auto_verify: false,
            expires: Duration::from_secs(60),
            max_pending: 0,
            limiter: Arc::new(SignUpLimiter::new(0, 0)),
        }),
        oidc: Some(routes::OidcOptions {
            providers: vec![Arc::new(
                OidcProvider::new(
                    "google",
                    &config::OidcProvider {
                        issuer: Some("https://accounts.google.com".to_string()),
                        client_id: Some("client".to_string()),
                        client_secret: Some("secret".to_string()),
                        redirect_uri: Some(
                            "https://localhost/auth/oauth2/oidc/google/callback".to_string(),
                        ),
                        ..Default::default()
                    },
                    reqwest::Client::new(),
                )
                .unwrap(),
            )],
            limiter: Arc::new(SignUpLimiter::new(0, 0)),
        }),
    });
    if let Err(e) = runtime.block_on(async { model.close().await }) {
        return Err(format!("close model error: {}", e));
    }
    Ok(())
}
