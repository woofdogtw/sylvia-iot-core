use bytes::Bytes;
use laboratory::{SpecContext, Suite, describe, expect};
use reqwest::{Method, StatusCode};

use sylvia_iot_auth::models::{self as sylvia_iot_auth_models, Model};
use sylvia_iot_corelib::client_config::{self, Config as ClientConfig};
use sylvia_iot_sdk::api::http::{Client as SdkClient, ClientOptions};

use super::{CLIENT_ID, CLIENT_SECRET, STATE, USER_ID, after_all_fn, before_all_fn};
use crate::TestState;

pub fn suite() -> Suite<TestState> {
    describe("http", |context| {
        context.it("new()", test_new);
        context.it("request()", test_req);
        context.it("request() with refreshing token", test_req_refresh);
        context.it("request() with error", test_req_err);

        context.before_all(before_all_fn).after_all(after_all_fn);
    })
}

fn test_new(_: &mut SpecContext<TestState>) -> Result<(), String> {
    let opts = ClientOptions::new(
        crate::TEST_AUTH_BASE.to_string(),
        crate::TEST_COREMGR_BASE.to_string(),
        CLIENT_ID.to_string(),
        CLIENT_SECRET.to_string(),
    );
    SdkClient::new(opts)?;

    let tls = client_config::tls_config(&ClientConfig {
        insecure: Some(true),
        ..Default::default()
    })?;
    let opts = ClientOptions::new(
        crate::TEST_AUTH_BASE.to_string(),
        crate::TEST_COREMGR_BASE.to_string(),
        CLIENT_ID.to_string(),
        CLIENT_SECRET.to_string(),
    )
    .connect_timeout_millis(0)
    .read_timeout_millis(1000)
    .tls_config(tls);
    SdkClient::new(opts)?;

    Ok(())
}

fn test_req(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    runtime.block_on(async move {
        let opts = ClientOptions::new(
            crate::TEST_AUTH_BASE.to_string(),
            crate::TEST_COREMGR_BASE.to_string(),
            CLIENT_ID.to_string(),
            CLIENT_SECRET.to_string(),
        );
        let mut client = SdkClient::new(opts)?;

        let result = client.request(Method::GET, "/api/v1/user", None).await;
        expect(result.is_ok()).to_equal(true)?;

        // Request twice to use in memory token.
        let result = client
            .request(
                Method::GET,
                "/api/v1/user",
                Some(Bytes::copy_from_slice(b"test")),
            )
            .await;
        expect(result.is_ok()).to_equal(true)
    })?;

    Ok(())
}

fn test_req_refresh(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let auth_db = state.auth_db.as_ref().unwrap();

    runtime.block_on(async move {
        let opts = ClientOptions::new(
            crate::TEST_AUTH_BASE.to_string(),
            crate::TEST_COREMGR_BASE.to_string(),
            CLIENT_ID.to_string(),
            CLIENT_SECRET.to_string(),
        );
        let mut client = SdkClient::new(opts)?;

        let result = client.request(Method::GET, "/api/v1/user", None).await;
        expect(result.is_ok()).to_equal(true)?;

        let cond = sylvia_iot_auth_models::access_token::QueryCond {
            user_id: Some(USER_ID),
            ..Default::default()
        };
        if let Err(e) = auth_db.access_token().del(&cond).await {
            return Err(format!("remove access token error: {}", e));
        }
        let cond = sylvia_iot_auth_models::refresh_token::QueryCond {
            user_id: Some(USER_ID),
            ..Default::default()
        };
        if let Err(e) = auth_db.refresh_token().del(&cond).await {
            return Err(format!("remove refresh token error: {}", e));
        }

        // Request to cover refresh token.
        let result = client.request(Method::GET, "/api/v1/user", None).await;
        match result {
            Err(e) => return Err(format!("error: {:?}", e)),
            Ok(result) => expect(result.0).to_equal(StatusCode::OK),
        }
    })?;

    Ok(())
}

fn test_req_err(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    runtime.block_on(async move {
        let opts = ClientOptions::new(
            "".to_string(),
            crate::TEST_COREMGR_BASE.to_string(),
            CLIENT_ID.to_string(),
            CLIENT_SECRET.to_string(),
        );
        let mut client = SdkClient::new(opts)?;
        let result = client.request(Method::GET, "/api/v1/user", None).await;
        expect(result.is_err()).to_equal(true)?;

        let opts = ClientOptions::new(
            "http://localhost:1234".to_string(),
            crate::TEST_COREMGR_BASE.to_string(),
            CLIENT_ID.to_string(),
            CLIENT_SECRET.to_string(),
        );
        let mut client = SdkClient::new(opts)?;
        let result = client.request(Method::GET, "/api/v1/user", None).await;
        expect(result.is_err()).to_equal(true)?;

        let opts = ClientOptions::new(
            crate::TEST_AUTH_BASE.to_string(),
            "".to_string(),
            CLIENT_ID.to_string(),
            CLIENT_SECRET.to_string(),
        );
        let mut client = SdkClient::new(opts)?;
        let result = client.request(Method::GET, "/api/v1/user", None).await;
        expect(result.is_err()).to_equal(true)?;

        let opts = ClientOptions::new(
            crate::TEST_AUTH_BASE.to_string(),
            "http://localhost:1234".to_string(),
            CLIENT_ID.to_string(),
            CLIENT_SECRET.to_string(),
        );
        let mut client = SdkClient::new(opts)?;
        let result = client.request(Method::GET, "/api/v1/user", None).await;
        expect(result.is_err()).to_equal(true)?;

        let opts = ClientOptions::new(
            crate::TEST_AUTH_BASE.to_string(),
            crate::TEST_COREMGR_BASE.to_string(),
            "error".to_string(),
            CLIENT_SECRET.to_string(),
        );
        let mut client = SdkClient::new(opts)?;
        let result = client.request(Method::GET, "/api/v1/user", None).await;
        expect(result.is_err()).to_equal(true)
    })?;

    Ok(())
}
