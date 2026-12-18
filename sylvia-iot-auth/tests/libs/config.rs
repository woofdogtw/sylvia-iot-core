use std::{collections::HashMap, env, ffi::OsStr};

use clap::Command;
use laboratory::{SpecContext, expect};

use sylvia_iot_auth::libs::config::{self, Config};
use sylvia_iot_corelib::constants::DbEngine;

use crate::TestState;

/// Test [`config::reg_args`].
pub fn reg_args(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    config::reg_args(Command::new("test"));
    Ok(())
}

/// Test [`config::read_args`].
pub fn read_args(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    // Default.
    let args = config::reg_args(Command::new("test")).get_matches_from(vec!["test"]);
    let conf = config::read_args(&args);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(config::DEF_ENGINE)?;
    expect(conf.db.as_ref().unwrap().mongodb.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().sqlite.is_some()).to_equal(true)?;
    let db_conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
    expect(db_conf.url.as_ref().unwrap().as_str()).to_equal(config::DEF_MONGODB_URL)?;
    expect(db_conf.database.as_ref().unwrap().as_str()).to_equal(config::DEF_MONGODB_DB)?;
    expect(db_conf.pool_size).to_equal(None)?;
    let db_conf = conf.db.as_ref().unwrap().sqlite.as_ref().unwrap();
    expect(db_conf.path.as_ref().unwrap().as_str()).to_equal(config::DEF_SQLITE_PATH)?;
    expect(conf.api_scopes.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect(conf.templates.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect_extra(
        &conf,
        config::DEF_UNVERIFIED_USER_RETENTION,
        config::DEF_UNVERIFIED_USER_INTERVAL,
        &[],
        (
            config::DEF_LOGIN_ACCOUNT_MAX_FAILURES,
            config::DEF_LOGIN_IP_MAX_ATTEMPTS,
        ),
    )?;
    expect_sign_up(&conf, false, def_sign_up())?;
    expect_oidc(&conf, None)?;

    // Modified default by command-line arguments.
    let args = vec![
        "test",
        "--auth.db.engine",
        "mongodb",
        "--auth.db.mongodb.url",
        "url1",
        "--auth.db.mongodb.database",
        "db1",
        "--auth.db.mongodb.poolsize",
        "11",
        "--auth.db.sqlite.path",
        "path1",
        "--auth.api-scopes",
        "{\"key11\":[\"value11\"]}",
        "--auth.templates",
        "{\"key12\":\"value12\"}",
        "--auth.unverified-user.retention",
        "100",
        "--auth.unverified-user.interval",
        "10",
        "--auth.login.trusted-proxies",
        "[\"10.0.0.1\"]",
        "--auth.login.account-max-failures",
        "1",
        "--auth.login.ip-max-attempts",
        "11",
        "--auth.self-dev",
        "true",
        "--auth.sign-up.enabled",
        "true",
        "--auth.sign-up.auto-verify",
        "true",
        "--auth.sign-up.expires",
        "101",
        "--auth.sign-up.max-pending",
        "102",
        "--auth.sign-up.ip-max-attempts",
        "103",
        "--auth.sign-up.max-attempts",
        "104",
        "--auth.oidc",
        "{\"cli\":{\"issuer\":\"https://cli\",\"autoCreate\":false}}",
    ];
    let args = config::reg_args(Command::new("test")).get_matches_from(args);
    let conf = config::read_args(&args);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(DbEngine::MONGODB)?;
    expect(conf.db.as_ref().unwrap().mongodb.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().sqlite.is_some()).to_equal(true)?;
    let db_conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
    expect(db_conf.url.as_ref().unwrap().as_str()).to_equal("url1")?;
    expect(db_conf.database.as_ref().unwrap().as_str()).to_equal("db1")?;
    expect(db_conf.pool_size).to_equal(Some(11))?;
    let db_conf = conf.db.as_ref().unwrap().sqlite.as_ref().unwrap();
    expect(db_conf.path.as_ref().unwrap().as_str()).to_equal("path1")?;
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    map.insert("key11".to_string(), vec!["value11".to_string()]);
    expect(conf.api_scopes.as_ref()).to_equal(Some(&map))?;
    let mut map: HashMap<String, String> = HashMap::new();
    map.insert("key12".to_string(), "value12".to_string());
    expect(conf.templates.as_ref()).to_equal(Some(&map))?;
    expect_extra(&conf, 100, 10, &["10.0.0.1"], (1, 11))?;
    expect_sign_up(&conf, true, (true, true, 101, 102, 103, 104))?;
    expect_oidc(&conf, Some(("cli", "https://cli", false, vec![])))?;

    let args = vec![
        "test",
        "--auth.db.engine",
        "sqlite",
        "--auth.api-scopes",
        "",
        "--auth.templates",
        "",
    ];
    let args = config::reg_args(Command::new("test")).get_matches_from(args);
    let conf = config::read_args(&args);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(DbEngine::SQLITE)?;
    expect(conf.api_scopes.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect(conf.templates.as_ref()).to_equal(Some(&HashMap::new()))?;

    // Test wrong command-line arguments.
    let args = vec![
        "test",
        "--auth.api-scopes",
        "{",
        "--auth.templates",
        "}",
        "--auth.login.trusted-proxies",
        "[",
    ];
    let args = config::reg_args(Command::new("test")).get_matches_from(args);
    let conf = config::read_args(&args);
    expect(conf.api_scopes.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect(conf.templates.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect_extra(
        &conf,
        config::DEF_UNVERIFIED_USER_RETENTION,
        config::DEF_UNVERIFIED_USER_INTERVAL,
        &[],
        (
            config::DEF_LOGIN_ACCOUNT_MAX_FAILURES,
            config::DEF_LOGIN_IP_MAX_ATTEMPTS,
        ),
    )?;
    expect_sign_up(&conf, false, def_sign_up())?;

    // Clear command-line arguments.
    let args = config::reg_args(Command::new("test")).get_matches_from(vec!["test"]);

    // Modified default by environment variables.
    set_env_var("AUTH_DB_ENGINE", "mongodb");
    set_env_var("AUTH_DB_MONGODB_URL", "url2");
    set_env_var("AUTH_DB_MONGODB_DATABASE", "db2");
    set_env_var("AUTH_DB_MONGODB_POOLSIZE", "12");
    set_env_var("AUTH_DB_SQLITE_PATH", "path2");
    set_env_var("AUTH_API_SCOPES", "{\"key21\":[\"value21\"]}");
    set_env_var("AUTH_TEMPLATES", "{\"key22\":\"value22\"}");
    set_env_var("AUTH_UNVERIFIED_USER_RETENTION", "200");
    set_env_var("AUTH_UNVERIFIED_USER_INTERVAL", "20");
    set_env_var("AUTH_LOGIN_TRUSTED_PROXIES", "[\"10.0.0.2\"]");
    set_env_var("AUTH_LOGIN_ACCOUNT_MAX_FAILURES", "2");
    set_env_var("AUTH_LOGIN_IP_MAX_ATTEMPTS", "12");
    set_env_var("AUTH_SELF_DEV", "true");
    set_env_var("AUTH_SIGN_UP_ENABLED", "true");
    set_env_var("AUTH_SIGN_UP_AUTO_VERIFY", "true");
    set_env_var("AUTH_SIGN_UP_EXPIRES", "201");
    set_env_var("AUTH_SIGN_UP_MAX_PENDING", "202");
    set_env_var("AUTH_SIGN_UP_IP_MAX_ATTEMPTS", "203");
    set_env_var("AUTH_SIGN_UP_MAX_ATTEMPTS", "204");
    set_env_var(
        "AUTH_OIDC",
        "{\"env\":{\"issuer\":\"https://env\",\"allowedDomains\":[\"gmail.com\"]}}",
    );
    let conf = config::read_args(&args);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(DbEngine::MONGODB)?;
    expect(conf.db.as_ref().unwrap().mongodb.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().sqlite.is_some()).to_equal(true)?;
    let db_conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
    expect(db_conf.url.as_ref().unwrap().as_str()).to_equal("url2")?;
    expect(db_conf.database.as_ref().unwrap().as_str()).to_equal("db2")?;
    expect(db_conf.pool_size).to_equal(Some(12))?;
    let db_conf = conf.db.as_ref().unwrap().sqlite.as_ref().unwrap();
    expect(db_conf.path.as_ref().unwrap().as_str()).to_equal("path2")?;
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    map.insert("key21".to_string(), vec!["value21".to_string()]);
    expect(conf.api_scopes.as_ref()).to_equal(Some(&map))?;
    let mut map: HashMap<String, String> = HashMap::new();
    map.insert("key22".to_string(), "value22".to_string());
    expect(conf.templates.as_ref()).to_equal(Some(&map))?;
    expect_extra(&conf, 200, 20, &["10.0.0.2"], (2, 12))?;
    expect_sign_up(&conf, true, (true, true, 201, 202, 203, 204))?;
    expect_oidc(&conf, Some(("env", "https://env", true, vec!["gmail.com"])))?;

    set_env_var("AUTH_DB_ENGINE", "sqlite");
    set_env_var("AUTH_API_SCOPES", "");
    set_env_var("AUTH_TEMPLATES", "");
    let conf = config::read_args(&args);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(DbEngine::SQLITE)?;
    expect(conf.api_scopes.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect(conf.templates.as_ref()).to_equal(Some(&HashMap::new()))?;

    // Test wrong environment variables.
    set_env_var("AUTH_DB_ENGINE", "test2");
    set_env_var("AUTH_DB_MONGODB_POOLSIZE", "12_000");
    set_env_var("AUTH_API_SCOPES", "}");
    set_env_var("AUTH_TEMPLATES", "{");
    set_env_var("AUTH_UNVERIFIED_USER_RETENTION", "x");
    set_env_var("AUTH_UNVERIFIED_USER_INTERVAL", "0");
    set_env_var("AUTH_LOGIN_TRUSTED_PROXIES", "[");
    set_env_var("AUTH_LOGIN_ACCOUNT_MAX_FAILURES", "x");
    set_env_var("AUTH_LOGIN_IP_MAX_ATTEMPTS", "-1");
    set_env_var("AUTH_SELF_DEV", "x");
    set_env_var("AUTH_SIGN_UP_ENABLED", "1");
    set_env_var("AUTH_SIGN_UP_AUTO_VERIFY", "x");
    set_env_var("AUTH_SIGN_UP_EXPIRES", "0");
    set_env_var("AUTH_SIGN_UP_MAX_PENDING", "x");
    set_env_var("AUTH_SIGN_UP_IP_MAX_ATTEMPTS", "-1");
    set_env_var("AUTH_SIGN_UP_MAX_ATTEMPTS", "x");
    set_env_var("AUTH_OIDC", "{");
    let args = config::reg_args(Command::new("test")).get_matches_from(vec!["test"]);
    let conf = config::read_args(&args);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(config::DEF_ENGINE)?;
    expect(conf.db.as_ref().unwrap().mongodb.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().sqlite.is_some()).to_equal(true)?;
    let db_conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
    expect(db_conf.pool_size).to_equal(None)?;
    expect(conf.api_scopes.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect(conf.templates.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect_extra(
        &conf,
        config::DEF_UNVERIFIED_USER_RETENTION,
        config::DEF_UNVERIFIED_USER_INTERVAL,
        &[],
        (
            config::DEF_LOGIN_ACCOUNT_MAX_FAILURES,
            config::DEF_LOGIN_IP_MAX_ATTEMPTS,
        ),
    )?;
    expect_sign_up(&conf, false, def_sign_up())?;
    expect_oidc(&conf, None)?;

    // Test command-line arguments overwrite environment variables.
    let args = vec![
        "test",
        "--auth.db.engine",
        "mongodb",
        "--auth.db.mongodb.url",
        "url3",
        "--auth.db.mongodb.database",
        "db3",
        "--auth.db.mongodb.poolsize",
        "13",
        "--auth.db.sqlite.path",
        "path3",
        "--auth.api-scopes",
        "{\"key31\":[\"value31\"]}",
        "--auth.templates",
        "{\"key32\":\"value32\"}",
        "--auth.unverified-user.retention",
        "300",
        "--auth.unverified-user.interval",
        "30",
        "--auth.login.trusted-proxies",
        "[\"10.0.0.3\"]",
        "--auth.login.account-max-failures",
        "3",
        "--auth.login.ip-max-attempts",
        "13",
        "--auth.self-dev",
        "false",
        "--auth.sign-up.enabled",
        "false",
        "--auth.sign-up.auto-verify",
        "false",
        "--auth.sign-up.expires",
        "301",
        "--auth.sign-up.max-pending",
        "302",
        "--auth.sign-up.ip-max-attempts",
        "303",
        "--auth.sign-up.max-attempts",
        "304",
        "--auth.oidc",
        "{\"cli3\":{\"issuer\":\"https://cli3\"}}",
    ];
    set_env_var("AUTH_DB_ENGINE", "sqlite");
    set_env_var("AUTH_DB_MONGODB_URL", "url4");
    set_env_var("AUTH_DB_MONGODB_DATABASE", "db4");
    set_env_var("AUTH_DB_MONGODB_POOLSIZE", "14");
    set_env_var("AUTH_DB_SQLITE_PATH", "path4");
    set_env_var("AUTH_API_SCOPES", "{\"key41\":[\"value41\"]}");
    set_env_var("AUTH_TEMPLATES", "{\"key42\":\"value42\"}");
    set_env_var("AUTH_UNVERIFIED_USER_RETENTION", "400");
    set_env_var("AUTH_UNVERIFIED_USER_INTERVAL", "40");
    set_env_var("AUTH_LOGIN_TRUSTED_PROXIES", "[\"10.0.0.4\"]");
    set_env_var("AUTH_LOGIN_ACCOUNT_MAX_FAILURES", "4");
    set_env_var("AUTH_LOGIN_IP_MAX_ATTEMPTS", "14");
    set_env_var("AUTH_SELF_DEV", "true");
    set_env_var("AUTH_SIGN_UP_ENABLED", "true");
    set_env_var("AUTH_SIGN_UP_AUTO_VERIFY", "true");
    set_env_var("AUTH_SIGN_UP_EXPIRES", "401");
    set_env_var("AUTH_SIGN_UP_MAX_PENDING", "402");
    set_env_var("AUTH_SIGN_UP_IP_MAX_ATTEMPTS", "403");
    set_env_var("AUTH_SIGN_UP_MAX_ATTEMPTS", "404");
    set_env_var("AUTH_OIDC", "{\"env4\":{\"issuer\":\"https://env4\"}}");
    let args = config::reg_args(Command::new("test")).get_matches_from(args);
    let conf = config::read_args(&args);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(DbEngine::MONGODB)?;
    expect(conf.db.as_ref().unwrap().mongodb.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().sqlite.is_some()).to_equal(true)?;
    let db_conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
    expect(db_conf.url.as_ref().unwrap().as_str()).to_equal("url3")?;
    expect(db_conf.database.as_ref().unwrap().as_str()).to_equal("db3")?;
    expect(db_conf.pool_size).to_equal(Some(13))?;
    let db_conf = conf.db.as_ref().unwrap().sqlite.as_ref().unwrap();
    expect(db_conf.path.as_ref().unwrap().as_str()).to_equal("path3")?;
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    map.insert("key31".to_string(), vec!["value31".to_string()]);
    expect(conf.api_scopes.as_ref()).to_equal(Some(&map))?;
    let mut map: HashMap<String, String> = HashMap::new();
    map.insert("key32".to_string(), "value32".to_string());
    expect(conf.templates.as_ref()).to_equal(Some(&map))?;
    expect_extra(&conf, 300, 30, &["10.0.0.3"], (3, 13))?;
    expect_sign_up(&conf, false, (false, false, 301, 302, 303, 304))?;
    expect_oidc(&conf, Some(("cli3", "https://cli3", true, vec![])))
}

/// Test [`config::apply_default`].
pub fn apply_default(_context: &mut SpecContext<TestState>) -> Result<(), String> {
    let conf = Config {
        ..Default::default()
    };
    let conf = config::apply_default(&conf);
    expect_extra(
        &conf,
        config::DEF_UNVERIFIED_USER_RETENTION,
        config::DEF_UNVERIFIED_USER_INTERVAL,
        &[],
        (
            config::DEF_LOGIN_ACCOUNT_MAX_FAILURES,
            config::DEF_LOGIN_IP_MAX_ATTEMPTS,
        ),
    )?;
    expect_sign_up(&conf, false, def_sign_up())?;
    expect_oidc(&conf, None)?;
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(config::DEF_ENGINE)?;
    expect(conf.db.as_ref().unwrap().mongodb.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().sqlite.is_some()).to_equal(true)?;
    let db_conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
    expect(db_conf.url.as_ref().unwrap().as_str()).to_equal(config::DEF_MONGODB_URL)?;
    expect(db_conf.database.as_ref().unwrap().as_str()).to_equal(config::DEF_MONGODB_DB)?;
    expect(db_conf.pool_size).to_equal(None)?;
    let db_conf = conf.db.as_ref().unwrap().sqlite.as_ref().unwrap();
    expect(db_conf.path.as_ref().unwrap().as_str()).to_equal(config::DEF_SQLITE_PATH)?;
    expect(conf.api_scopes.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect(conf.templates.as_ref()).to_equal(Some(&HashMap::new()))?;

    let conf = Config {
        db: Some(config::Db {
            ..Default::default()
        }),
        ..Default::default()
    };
    let conf = config::apply_default(&conf);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(config::DEF_ENGINE)?;
    expect(conf.db.as_ref().unwrap().mongodb.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().sqlite.is_some()).to_equal(true)?;
    let db_conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
    expect(db_conf.url.as_ref().unwrap().as_str()).to_equal(config::DEF_MONGODB_URL)?;
    expect(db_conf.database.as_ref().unwrap().as_str()).to_equal(config::DEF_MONGODB_DB)?;
    expect(db_conf.pool_size).to_equal(None)?;
    let db_conf = conf.db.as_ref().unwrap().sqlite.as_ref().unwrap();
    expect(db_conf.path.as_ref().unwrap().as_str()).to_equal(config::DEF_SQLITE_PATH)?;
    expect(conf.api_scopes.as_ref()).to_equal(Some(&HashMap::new()))?;
    expect(conf.templates.as_ref()).to_equal(Some(&HashMap::new()))?;

    let conf = Config {
        db: Some(config::Db {
            engine: Some(DbEngine::MONGODB.to_string()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let conf = config::apply_default(&conf);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(DbEngine::MONGODB)?;

    let mut api_scopes: HashMap<String, Vec<String>> = HashMap::new();
    api_scopes.insert("api".to_string(), vec!["scope1".to_string()]);
    let mut templates: HashMap<String, String> = HashMap::new();
    templates.insert("template".to_string(), "path".to_string());
    let conf = Config {
        db: Some(config::Db {
            engine: Some("test".to_string()),
            mongodb: Some(config::MongoDb {
                url: Some("url".to_string()),
                database: Some("db".to_string()),
                pool_size: Some(11),
            }),
            sqlite: Some(config::Sqlite {
                path: Some("path".to_string()),
            }),
        }),
        api_scopes: Some(api_scopes.clone()),
        templates: Some(templates.clone()),
        unverified_user: Some(config::UnverifiedUser {
            retention: Some(0),
            interval: Some(0),
        }),
        login: Some(config::Login {
            trusted_proxies: Some(vec!["10.0.0.5".to_string()]),
            account_max_failures: Some(0),
            ip_max_attempts: Some(0),
        }),
        self_dev: Some(true),
        sign_up: Some(config::SignUp {
            enabled: Some(true),
            auto_verify: Some(true),
            expires: Some(0),
            max_pending: Some(0),
            ip_max_attempts: Some(0),
            max_attempts: Some(0),
        }),
        oidc: Some(HashMap::from([(
            "google".to_string(),
            config::OidcProvider {
                name: Some("Google".to_string()),
                issuer: Some("https://accounts.google.com".to_string()),
                auto_create: Some(false),
                allowed_domains: Some(vec!["gmail.com".to_string()]),
                ..Default::default()
            },
        )])),
    };
    let conf = config::apply_default(&conf);
    expect(conf.db.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().engine.as_ref().unwrap().as_str())
        .to_equal(config::DEF_ENGINE)?;
    expect(conf.db.as_ref().unwrap().mongodb.is_some()).to_equal(true)?;
    expect(conf.db.as_ref().unwrap().sqlite.is_some()).to_equal(true)?;
    let db_conf = conf.db.as_ref().unwrap().mongodb.as_ref().unwrap();
    expect(db_conf.url.as_ref().unwrap().as_str()).to_equal("url")?;
    expect(db_conf.database.as_ref().unwrap().as_str()).to_equal("db")?;
    expect(db_conf.pool_size).to_equal(Some(11))?;
    let db_conf = conf.db.as_ref().unwrap().sqlite.as_ref().unwrap();
    expect(db_conf.path.as_ref().unwrap().as_str()).to_equal("path")?;
    expect(conf.api_scopes.as_ref()).to_equal(Some(&api_scopes))?;
    expect(conf.templates.as_ref()).to_equal(Some(&templates))?;
    expect_extra(
        &conf,
        0,
        config::DEF_UNVERIFIED_USER_INTERVAL,
        &["10.0.0.5"],
        (0, 0),
    )?;
    expect_sign_up(
        &conf,
        true,
        (true, true, config::DEF_SIGN_UP_EXPIRES, 0, 0, 0),
    )?;
    let provider = conf.oidc.as_ref().unwrap().get("google").unwrap();
    expect(provider.name.as_deref()).to_equal(Some("Google"))?;
    expect_oidc(
        &conf,
        Some((
            "google",
            "https://accounts.google.com",
            false,
            vec!["gmail.com"],
        )),
    )
}

/// To check the unverified user and login configurations.
fn expect_extra(
    conf: &Config,
    retention: u64,
    interval: u64,
    proxies: &[&str],
    limits: (u32, u32),
) -> Result<(), String> {
    let unverified_user = conf.unverified_user.as_ref().unwrap();
    expect(unverified_user.retention).to_equal(Some(retention))?;
    expect(unverified_user.interval).to_equal(Some(interval))?;
    let proxies: Vec<String> = proxies.iter().map(|p| p.to_string()).collect();
    let login = conf.login.as_ref().unwrap();
    expect(login.trusted_proxies.as_ref()).to_equal(Some(&proxies))?;
    expect(login.account_max_failures).to_equal(Some(limits.0))?;
    expect(login.ip_max_attempts).to_equal(Some(limits.1))
}

/// The default sign-up configurations.
fn def_sign_up() -> (bool, bool, u64, u64, u32, u32) {
    (
        false,
        false,
        config::DEF_SIGN_UP_EXPIRES,
        config::DEF_SIGN_UP_MAX_PENDING,
        config::DEF_SIGN_UP_IP_MAX_ATTEMPTS,
        config::DEF_SIGN_UP_MAX_ATTEMPTS,
    )
}

/// To check the self dev and sign-up configurations.
fn expect_sign_up(
    conf: &Config,
    self_dev: bool,
    sign_up: (bool, bool, u64, u64, u32, u32),
) -> Result<(), String> {
    expect(conf.self_dev).to_equal(Some(self_dev))?;
    let conf = conf.sign_up.as_ref().unwrap();
    expect(conf.enabled).to_equal(Some(sign_up.0))?;
    expect(conf.auto_verify).to_equal(Some(sign_up.1))?;
    expect(conf.expires).to_equal(Some(sign_up.2))?;
    expect(conf.max_pending).to_equal(Some(sign_up.3))?;
    expect(conf.ip_max_attempts).to_equal(Some(sign_up.4))?;
    expect(conf.max_attempts).to_equal(Some(sign_up.5))
}

/// To check the only OpenID Connect provider with the default name, or no providers.
fn expect_oidc(
    conf: &Config,
    provider: Option<(&str, &str, bool, Vec<&str>)>,
) -> Result<(), String> {
    let providers = conf.oidc.as_ref().unwrap();
    let (id, issuer, auto_create, domains) = match provider {
        None => return expect(providers.len()).to_equal(0),
        Some(provider) => provider,
    };
    expect(providers.len()).to_equal(1)?;
    let provider = match providers.get(id) {
        None => return Err(format!("no provider {}", id)),
        Some(provider) => provider,
    };
    if id != "google" {
        expect(provider.name.as_deref()).to_equal(Some(id))?;
    }
    expect(provider.issuer.as_deref()).to_equal(Some(issuer))?;
    expect(provider.auto_create).to_equal(Some(auto_create))?;
    let domains: Vec<String> = domains.iter().map(|d| d.to_string()).collect();
    expect(provider.allowed_domains.as_ref()).to_equal(Some(&domains))
}

fn set_env_var(key: &str, val: &str) {
    unsafe {
        env::set_var(&OsStr::new(key), val);
    }
}
