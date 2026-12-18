use std::{collections::HashMap, net::SocketAddr, time::Duration};

use axum::{
    Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, Request},
    http::{HeaderValue, Method, StatusCode, header},
    response::IntoResponse,
    routing,
};
use axum_test::TestServer;
use jiff::{SignedDuration, Timestamp};
use laboratory::{SpecContext, expect};
use tokio::runtime::Runtime;
use tower::ServiceExt;

use sylvia_iot_auth::{
    libs::config::{
        Config, Db as DbConfig, Login, MongoDb as MongoDbConfig, SignUp, Sqlite as SqliteConfig,
    },
    models::{
        access_token::AccessToken,
        login_session::LoginSession,
        refresh_token::RefreshToken,
        user::{
            ListQueryCond as UserListQueryCond, QueryCond as UserQueryCond, Updates as UserUpdates,
        },
    },
    routes::{
        self,
        oauth2::middleware::{AuthService, RoleScopeType},
    },
};
use sylvia_iot_corelib::{constants::DbEngine, strings};

use super::{
    super::{libs::create_user, read_location},
    STATE, TestState, request,
    response::{self, OAuth2Error},
};

const ACCESS_DENIED: &'static str = "access_denied";
const INVALID_AUTH: &'static str = "invalid_auth";
const INVALID_CLIENT: &'static str = "invalid_client";
const INVALID_GRANT: &'static str = "invalid_grant";
const INVALID_REQUEST: &'static str = "invalid_request";
const INVALID_SCOPE: &'static str = "invalid_scope";
const UNSUPPORTED_GRANT_TYPE: &'static str = "unsupported_grant_type";
const UNSUPPORTED_RESPONSE_TYPE: &'static str = "unsupported_response_type";
const ALLOW_VALUE: &'static str = "yes";
const TOO_MANY_ATTEMPTS: &'static str = "Too many attempts";
const TOO_MANY_PENDING: &'static str = "Too many accounts are waiting for verification";
const SIGN_UP_LINK: &'static str = "/auth/oauth2/signup?state=";

pub fn get_auth(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_get_auth(
        runtime,
        routes_state,
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthRequest {
        response_type: "type".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_auth(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: "uri".to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_auth(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "id".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_auth(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_auth(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope3".to_string()),
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_auth(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("\\".to_string()),
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_auth(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    // PKCE with the S256 method is required.
    for (challenge, method) in [
        (None, Some("S256")),
        (Some(crate::TEST_CODE_CHALLENGE), None),
        (Some(crate::TEST_CODE_CHALLENGE), Some("plain")),
    ] {
        let params = request::GetAuthRequest {
            response_type: "code".to_string(),
            redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
            client_id: "public".to_string(),
            scope: None,
            state: None,
            code_challenge: challenge.map(|v| v.to_string()),
            code_challenge_method: method.map(|v| v.to_string()),
        };
        test_get_auth(
            runtime,
            routes_state,
            Some(&params),
            StatusCode::FOUND,
            INVALID_REQUEST,
        )?;
    }

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_auth(runtime, routes_state, Some(&params), StatusCode::FOUND, "")?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_auth(runtime, routes_state, Some(&params), StatusCode::FOUND, "")
}

pub fn get_login(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_get_login(
        runtime,
        routes_state,
        None,
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    test_get_login(
        runtime,
        routes_state,
        None,
        Some(""),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    test_get_login(
        runtime,
        routes_state,
        None,
        Some("state"),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthRequest {
        response_type: "type".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        StatusCode::OK,
        "",
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        StatusCode::OK,
        "",
    )?;

    // The page uses the validated state, so unknown parameters are dropped and the content is
    // encoded.
    let app = Router::new().merge(routes::new_service(routes_state));
    let server = TestServer::new(app);
    let raw_state = format!(
        "response_type=code&client_id=public&{}&code_challenge={}&code_challenge_method=S256\
         &state=\"><script>alert(1)</script>&allow=yes",
        serde_urlencoded::to_string([("redirect_uri", crate::TEST_REDIRECT_URI)]).unwrap(),
        crate::TEST_CODE_CHALLENGE
    );
    let req = server
        .get("/auth/oauth2/login")
        .add_query_param("state", raw_state.as_str());
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;
    let body = resp.text();
    expect(body.contains("allow=yes")).to_equal(false)?;
    expect(body.contains("<script>alert(1)</script>")).to_equal(false)
}

pub fn post_login(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_post_login(
        runtime,
        routes_state,
        None,
        None,
        ("user", "user"),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    test_post_login(
        runtime,
        routes_state,
        None,
        Some(""),
        ("user", "user"),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    test_post_login(
        runtime,
        routes_state,
        None,
        Some("state"),
        ("user", "user"),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthRequest {
        response_type: "type".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("u", "user"),
        StatusCode::BAD_REQUEST,
        INVALID_AUTH,
    )?;
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "password"),
        StatusCode::BAD_REQUEST,
        INVALID_AUTH,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        "",
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        "",
    )?;

    // The redirection uses the validated state, so unknown parameters are dropped.
    let app = Router::new().merge(routes::new_service(routes_state));
    let server = TestServer::new(app);
    let raw_state = format!(
        "response_type=code&client_id=public&{}&code_challenge={}&code_challenge_method=S256\
         &allow=yes",
        serde_urlencoded::to_string([("redirect_uri", crate::TEST_REDIRECT_URI)]).unwrap(),
        crate::TEST_CODE_CHALLENGE
    );
    let req = server
        .post("/auth/oauth2/login")
        .form(&request::PostLoginRequest {
            account: "user".to_string(),
            password: "user".to_string(),
            state: raw_state,
        });
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::FOUND)?;
    let location = read_location(&resp)?;
    expect(location.as_str().contains("allow=")).to_equal(false)?;
    expect(location.as_str().contains(crate::TEST_CODE_CHALLENGE)).to_equal(true)?;
    expect(location.as_str().contains("session_id=")).to_equal(true)
}

pub fn get_authorize(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let session_id = match test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        "",
    )? {
        None => return Err("get no session ID".to_string()),
        Some(session_id) => session_id,
    };

    test_get_authorize(
        runtime,
        routes_state,
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    // PKCE is required.
    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        code_challenge: None,
        code_challenge_method: None,
    };
    test_get_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthorizeRequest {
        response_type: "type".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        UNSUPPORTED_RESPONSE_TYPE,
    )?;

    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: "uri".to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "id".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope3".to_string()),
        state: None,
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_authorize(runtime, routes_state, Some(&params), StatusCode::OK, "")?;

    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: Some("public-state".to_string()),
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_authorize(runtime, routes_state, Some(&params), StatusCode::OK, "")?;

    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: None,
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_get_authorize(runtime, routes_state, Some(&params), StatusCode::OK, "")?;

    // GET cannot allow the authorization, and the content in the grant page is HTML-escaped.
    let params = request::GetAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: Some("\"><script>alert(1)</script>".to_string()),
        session_id: session_id.clone(),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let app = Router::new().merge(routes::new_service(routes_state));
    let server = TestServer::new(app);
    let req = server
        .get("/auth/oauth2/authorize")
        .add_query_params(&params)
        .add_query_param("allow", ALLOW_VALUE);
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;
    let body = resp.text();
    expect(body.contains("<script>alert(1)</script>")).to_equal(false)?;
    expect(body.contains("&quot;&gt;&lt;script&gt;")).to_equal(true)
}

pub fn post_authorize(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let session_id = match test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        "",
    )? {
        None => return Err("get no session ID".to_string()),
        Some(session_id) => session_id,
    };

    test_post_authorize(
        runtime,
        routes_state,
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::PostAuthorizeRequest {
        response_type: "type".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        allow: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        UNSUPPORTED_RESPONSE_TYPE,
    )?;

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: "uri".to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        allow: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "id".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        allow: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        allow: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(runtime, routes_state, Some(&params), StatusCode::OK, "")?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let session_id = match test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        "",
    )? {
        None => return Err("get no session ID".to_string()),
        Some(session_id) => session_id,
    };

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        allow: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope3".to_string()),
        state: None,
        session_id: session_id.clone(),
        allow: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        INVALID_SCOPE,
    )?;

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: None,
        session_id: session_id.clone(),
        allow: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(runtime, routes_state, Some(&params), StatusCode::OK, "")?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let session_id = match test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        "",
    )? {
        None => return Err("get no session ID".to_string()),
        Some(session_id) => session_id,
    };

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        session_id: session_id.clone(),
        allow: Some("no".to_string()),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        ACCESS_DENIED,
    )?;

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: None,
        session_id: session_id.clone(),
        allow: Some("no".to_string()),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::FOUND,
        ACCESS_DENIED,
    )?;

    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: Some("public-state".to_string()),
        session_id: session_id.clone(),
        allow: Some(ALLOW_VALUE.to_string()),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    // The session is removed after denying.
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_AUTH,
    )?;

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let session_id = match test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        "",
    )? {
        None => return Err("get no session ID".to_string()),
        Some(session_id) => session_id,
    };

    // The session of the public client cannot be used for the private client.
    let params = request::PostAuthorizeRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: None,
        session_id: session_id.clone(),
        allow: Some(ALLOW_VALUE.to_string()),
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_AUTH,
    )?;

    // The session can be used only once.
    let login_params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "private".to_string(),
        scope: Some("scope1".to_string()),
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let session_id = match test_post_login(
        runtime,
        routes_state,
        Some(&login_params),
        None,
        ("user", "user"),
        StatusCode::FOUND,
        "",
    )? {
        None => return Err("get no session ID".to_string()),
        Some(session_id) => session_id,
    };
    let params = request::PostAuthorizeRequest {
        session_id,
        ..params
    };
    test_post_authorize(runtime, routes_state, Some(&params), StatusCode::FOUND, "")?;
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_AUTH,
    )?;

    // Expired sessions cannot be used.
    let session = LoginSession {
        session_id: "session_id_expired".to_string(),
        expires_at: Timestamp::now() - SignedDuration::from_mins(1),
        user_id: "user".to_string(),
        client_id: "private".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
    };
    if let Err(e) =
        runtime.block_on(async { routes_state.model.login_session().add(&session).await })
    {
        return Err(format!("add expired session error: {}", e));
    }
    let params = request::PostAuthorizeRequest {
        session_id: session.session_id.clone(),
        ..params
    };
    test_post_authorize(
        runtime,
        routes_state,
        Some(&params),
        StatusCode::BAD_REQUEST,
        INVALID_AUTH,
    )?;

    Ok(())
}

pub fn user_status(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let model = routes_state.model.clone();

    // A user with the legacy password hash (10000 rounds) of `legacy`.
    let mut user = create_user("legacy", Timestamp::now(), HashMap::new());
    user.password = "83aa57aeac5fbf0d4e25fb944629c7bb915bd874c112e95bd3abe7b2075086d0".to_string();
    if let Err(e) = runtime.block_on(async { model.user().add(&user).await }) {
        return Err(format!("add user error: {}", e));
    }

    // The legacy hash is upgraded after logging in.
    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    // The first login upgrades the hash with a new salt, and the second login keeps them.
    let mut upgraded: Option<(String, String)> = None;
    for _ in 0..2 {
        test_post_login(
            runtime,
            routes_state,
            Some(&params),
            None,
            ("legacy", "legacy"),
            StatusCode::FOUND,
            "",
        )?;
        let cond = UserQueryCond {
            user_id: Some("legacy"),
            account: None,
        };
        let user = match runtime.block_on(async { model.user().get(&cond).await }) {
            Err(e) => return Err(format!("get user error: {}", e)),
            Ok(None) => return Err("get no user".to_string()),
            Ok(Some(user)) => user,
        };
        expect(user.salt.as_str()).to_not_equal("legacy")?;
        expect(user.password.starts_with("$pbkdf2-sha256$i=600000$")).to_equal(true)?;
        expect(strings::password_verify(
            "legacy",
            user.salt.as_str(),
            user.password.as_str(),
        ))
        .to_equal(true)?;
        match upgraded.as_ref() {
            None => upgraded = Some((user.salt, user.password)),
            Some((salt, hash)) => {
                expect(user.salt.as_str()).to_equal(salt.as_str())?;
                expect(user.password.as_str()).to_equal(hash.as_str())?;
            }
        }
    }

    // Disabled or expired users cannot log in with the correct password.
    let dataset = [
        UserUpdates {
            disabled_at: Some(Some(Timestamp::now())),
            ..Default::default()
        },
        UserUpdates {
            disabled_at: Some(None),
            expired_at: Some(Some(Timestamp::now())),
            ..Default::default()
        },
    ];
    for updates in dataset.iter() {
        if let Err(e) = runtime.block_on(async { model.user().update("legacy", updates).await }) {
            return Err(format!("update user error: {}", e));
        }
        test_post_login(
            runtime,
            routes_state,
            Some(&params),
            None,
            ("legacy", "legacy"),
            StatusCode::BAD_REQUEST,
            INVALID_AUTH,
        )?;
    }
    let updates = UserUpdates {
        expired_at: Some(None),
        ..Default::default()
    };
    if let Err(e) = runtime.block_on(async { model.user().update("legacy", &updates).await }) {
        return Err(format!("update user error: {}", e));
    }

    // Tokens of disabled or expired users are invalid.
    let now = Timestamp::now();
    let access = AccessToken {
        access_token: "access_token_status".to_string(),
        refresh_token: Some("refresh_token_status".to_string()),
        expires_at: now + SignedDuration::from_hours(1),
        scope: None,
        client_id: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        user_id: "legacy".to_string(),
    };
    let refresh = RefreshToken {
        refresh_token: "refresh_token_status".to_string(),
        expires_at: now + SignedDuration::from_hours(1),
        scope: None,
        client_id: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        user_id: "legacy".to_string(),
    };
    if let Err(e) = runtime.block_on(async {
        model.access_token().add(&access).await?;
        model.refresh_token().add(&refresh).await
    }) {
        return Err(format!("add token error: {}", e));
    }
    let app = Router::new().merge(routes::new_service(routes_state));
    let server = TestServer::new(app);
    let tokeninfo = |expect_status: StatusCode| -> Result<(), String> {
        let req = server.get("/auth/api/v1/auth/tokeninfo").add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str("Bearer access_token_status").unwrap(),
        );
        let resp = runtime.block_on(async { req.await });
        expect(resp.status_code()).to_equal(expect_status)
    };
    let mut refresh_params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "refresh_token_status".to_string(),
        scope: None,
        client_id: None,
    };
    tokeninfo(StatusCode::OK)?;

    let updates_dataset = [
        UserUpdates {
            disabled_at: Some(Some(now)),
            ..Default::default()
        },
        UserUpdates {
            disabled_at: Some(None),
            expired_at: Some(Some(now - SignedDuration::from_mins(1))),
            ..Default::default()
        },
    ];
    for updates in updates_dataset.iter() {
        if let Err(e) = runtime.block_on(async { model.user().update("legacy", updates).await }) {
            return Err(format!("update user error: {}", e));
        }
        tokeninfo(StatusCode::UNAUTHORIZED)?;
        test_post_refresh(
            runtime,
            routes_state,
            Some(&mut refresh_params),
            None,
            StatusCode::BAD_REQUEST,
            INVALID_GRANT,
        )?;
    }

    // The tokens are valid again after the user is enabled.
    let updates = UserUpdates {
        expired_at: Some(None),
        ..Default::default()
    };
    if let Err(e) = runtime.block_on(async { model.user().update("legacy", &updates).await }) {
        return Err(format!("update user error: {}", e));
    }
    tokeninfo(StatusCode::OK)?;
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut refresh_params),
        None,
        StatusCode::OK,
        "",
    )?;

    // Unverified users cannot log in, use tokens or refresh tokens.
    let mut user = create_user("unverified", now, HashMap::new());
    user.verified_at = None;
    let access = AccessToken {
        access_token: "access_token_unverified".to_string(),
        refresh_token: Some("refresh_token_unverified".to_string()),
        user_id: "unverified".to_string(),
        ..access
    };
    let refresh = RefreshToken {
        refresh_token: "refresh_token_unverified".to_string(),
        user_id: "unverified".to_string(),
        ..refresh
    };
    if let Err(e) = runtime.block_on(async {
        model.user().add(&user).await?;
        model.access_token().add(&access).await?;
        model.refresh_token().add(&refresh).await
    }) {
        return Err(format!("add unverified user error: {}", e));
    }
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("unverified", "unverified"),
        StatusCode::BAD_REQUEST,
        INVALID_AUTH,
    )?;
    let req = server.get("/auth/api/v1/auth/tokeninfo").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str("Bearer access_token_unverified").unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::UNAUTHORIZED)?;
    let mut refresh_params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "refresh_token_unverified".to_string(),
        scope: None,
        client_id: None,
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut refresh_params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_GRANT,
    )?;
    Ok(())
}

pub fn post_login_limit(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let model = routes_state.model.clone();

    let user = create_user("limit", Timestamp::now(), HashMap::new());
    if let Err(e) = runtime.block_on(async { model.user().add(&user).await }) {
        return Err(format!("add user error: {}", e));
    }
    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let login = |auth: (&str, &str), status: StatusCode, error: &str| {
        test_post_login(
            runtime,
            routes_state,
            Some(&params),
            None,
            auth,
            status,
            error,
        )
    };

    // Failures less than the threshold do not lock the account, and a success clears failures.
    for _ in 0..4 {
        login(("limit", "wrong"), StatusCode::BAD_REQUEST, INVALID_AUTH)?;
    }
    login(("limit", "limit"), StatusCode::FOUND, "")?;
    // Five consecutive failures lock the account (case insensitive) even with the correct password.
    for _ in 0..5 {
        login(("LIMIT", "wrong"), StatusCode::BAD_REQUEST, INVALID_AUTH)?;
    }
    login(
        ("limit", "limit"),
        StatusCode::TOO_MANY_REQUESTS,
        TOO_MANY_ATTEMPTS,
    )?;
    // Spaces around the account are ignored.
    login(
        (" limit\t", "limit"),
        StatusCode::TOO_MANY_REQUESTS,
        TOO_MANY_ATTEMPTS,
    )?;
    // Nonexistent accounts get the same response.
    for _ in 0..5 {
        login(("nobody", "wrong"), StatusCode::BAD_REQUEST, INVALID_AUTH)?;
    }
    login(
        ("nobody", "wrong"),
        StatusCode::TOO_MANY_REQUESTS,
        TOO_MANY_ATTEMPTS,
    )?;

    // One IP address can try 20 times per minute. Attempts of locked accounts are counted without
    // verifying passwords. `X-Forwarded-For` of untrusted peers is ignored.
    let login_from = |auth: (&str, &str), peer: &str, forwarded_for: Option<&str>| {
        test_post_login_from(runtime, routes_state, &params, auth, peer, forwarded_for)
    };
    for _ in 0..20 {
        let status = login_from(("nobody", "wrong"), "192.0.2.1:1234", Some("192.0.2.2"))?;
        expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    }
    let status = login_from(("other", "wrong"), "192.0.2.1:1235", Some("192.0.2.3"))?;
    expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    let status = login_from(("other", "wrong"), "192.0.2.2:1234", None)?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    // IPv4-mapped IPv6 addresses are the same as IPv4 addresses.
    let status = login_from(("other", "wrong"), "[::ffff:192.0.2.1]:1234", None)?;
    expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;

    // `X-Forwarded-For` of trusted proxies is used. Trusted addresses in the list are skipped.
    let login = Login {
        trusted_proxies: Some(vec![
            "10.0.0.0/8".to_string(),
            "2001:db8::/32".to_string(),
            "198.51.100.1".to_string(),
        ]),
        ..Default::default()
    };
    let trusted = new_routes_state(runtime, state, login)?;
    let login_from = |auth: (&str, &str), peer: &str, forwarded_for: Option<&str>| {
        test_post_login_from(runtime, &trusted, &params, auth, peer, forwarded_for)
    };
    for _ in 0..5 {
        let status = login_from(("nobody", "wrong"), "10.0.0.1:1234", None)?;
        expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    }
    for _ in 0..19 {
        let forwarded_for = Some("203.0.113.1, 10.1.1.1, 198.51.100.1");
        let status = login_from(("nobody", "wrong"), "[2001:db8::1]:1234", forwarded_for)?;
        expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    }
    let status = login_from(
        ("other", "wrong"),
        "10.2.2.2:1234",
        Some("203.0.113.1, 10.1.1.1"),
    )?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    let status = login_from(("other", "wrong"), "10.2.2.2:1234", Some("203.0.113.1"))?;
    expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    // Invalid `X-Forwarded-For` values stop at the last valid address.
    let status = login_from(("other", "wrong"), "10.2.2.2:1234", Some("bad, 10.3.3.3"))?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    // Untrusted peers.
    let status = login_from(("other", "wrong"), "203.0.113.2:1234", Some("203.0.113.1"))?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;

    // Invalid trusted proxies.
    for proxy in ["bad", "10.0.0.0/33", "2001:db8::/129", "10.0.0.0/x"] {
        let login = Login {
            trusted_proxies: Some(vec![proxy.to_string()]),
            ..Default::default()
        };
        if new_routes_state(runtime, state, login).is_ok() {
            return Err(format!("trusted proxy {} should be invalid", proxy));
        }
    }

    // Configured limits.
    let login = Login {
        account_max_failures: Some(2),
        ip_max_attempts: Some(3),
        ..Default::default()
    };
    let custom = new_routes_state(runtime, state, login)?;
    let login = |auth: (&str, &str), status: StatusCode, error: &str| {
        test_post_login(runtime, &custom, Some(&params), None, auth, status, error)
    };
    for _ in 0..2 {
        login(("custom", "wrong"), StatusCode::BAD_REQUEST, INVALID_AUTH)?;
    }
    login(
        ("custom", "wrong"),
        StatusCode::TOO_MANY_REQUESTS,
        TOO_MANY_ATTEMPTS,
    )?;
    let login_from = |auth: (&str, &str), peer: &str| {
        test_post_login_from(runtime, &custom, &params, auth, peer, None)
    };
    for _ in 0..3 {
        let status = login_from(("custom", "wrong"), "192.0.2.1:1234")?;
        expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    }
    let status = login_from(("other", "wrong"), "192.0.2.1:1234")?;
    expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;

    // 0 disables the account limit.
    let login = Login {
        account_max_failures: Some(0),
        ..Default::default()
    };
    let no_account = new_routes_state(runtime, state, login)?;
    for _ in 0..6 {
        let auth = ("custom", "wrong");
        let status = StatusCode::BAD_REQUEST;
        test_post_login(
            runtime,
            &no_account,
            Some(&params),
            None,
            auth,
            status,
            INVALID_AUTH,
        )?;
    }

    // 0 disables the IP limit. Attempts of locked accounts do not verify passwords.
    let login = Login {
        account_max_failures: Some(1),
        ip_max_attempts: Some(0),
        ..Default::default()
    };
    let no_ip = new_routes_state(runtime, state, login)?;
    let login_from = |auth: (&str, &str), peer: &str| {
        test_post_login_from(runtime, &no_ip, &params, auth, peer, None)
    };
    let status = login_from(("custom", "wrong"), "192.0.2.1:1234")?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    for _ in 0..25 {
        let status = login_from(("custom", "wrong"), "192.0.2.1:1234")?;
        expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    }
    let status = login_from(("other", "wrong"), "192.0.2.1:1234")?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)
}

pub fn unverified_cleanup(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let model = routes_state.model.clone();

    // Only unverified users expired longer than the retention (30 days by default) are deleted.
    let now = Timestamp::now();
    let old = now - SignedDuration::from_hours(31 * 24);
    let dataset = [
        ("cleanup-old", None, Some(old), false),
        (
            "cleanup-recent",
            None,
            Some(now - SignedDuration::from_hours(24)),
            true,
        ),
        ("cleanup-verified", Some(now), Some(old), true),
    ];
    for (user_id, verified_at, expired_at, _) in dataset.iter() {
        let mut user = create_user(user_id, now, HashMap::new());
        user.verified_at = *verified_at;
        user.expired_at = *expired_at;
        if let Err(e) = runtime.block_on(async { model.user().add(&user).await }) {
            return Err(format!("add user error: {}", e));
        }
    }
    let access = AccessToken {
        access_token: "access_token_cleanup".to_string(),
        refresh_token: None,
        expires_at: now + SignedDuration::from_hours(1),
        scope: None,
        client_id: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        user_id: "cleanup-old".to_string(),
    };
    if let Err(e) = runtime.block_on(async { model.access_token().add(&access).await }) {
        return Err(format!("add token error: {}", e));
    }

    // A new state starts the cleanup immediately.
    let _new_state = new_routes_state(runtime, state, Login::default())?;
    let mut deleted = false;
    for _ in 0..50 {
        let cond = UserQueryCond {
            user_id: Some("cleanup-old"),
            account: None,
        };
        match runtime.block_on(async { model.user().get(&cond).await }) {
            Err(e) => return Err(format!("get user error: {}", e)),
            Ok(None) => {
                deleted = true;
                break;
            }
            Ok(Some(_)) => {
                runtime.block_on(async { tokio::time::sleep(Duration::from_millis(100)).await })
            }
        }
    }
    expect(deleted).to_equal(true)?;
    match runtime.block_on(async { model.access_token().get("access_token_cleanup").await }) {
        Err(e) => return Err(format!("get token error: {}", e)),
        Ok(token) => expect(token.is_none()).to_equal(true)?,
    }
    for (user_id, _, _, exist) in dataset.iter() {
        let cond = UserQueryCond {
            user_id: Some(user_id),
            account: None,
        };
        match runtime.block_on(async { model.user().get(&cond).await }) {
            Err(e) => return Err(format!("get user error: {}", e)),
            Ok(user) => {
                if user.is_some() != *exist {
                    return Err(format!("user {} exist: {}", user_id, user.is_some()));
                }
            }
        }
    }
    Ok(())
}

/// Test `GET /oauth2/signup` and `POST /oauth2/signup`.
pub fn signup(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let model = routes_state.model.clone();

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let login_state = serde_urlencoded::to_string(&params).unwrap();
    let query = serde_urlencoded::to_string(&[("state", login_state.as_str())]).unwrap();

    // Disabled by default: no link and no page.
    let (status, body) = test_get_page(runtime, routes_state, "login", query.as_str())?;
    expect(status).to_equal(StatusCode::OK)?;
    expect_contains(&body, SIGN_UP_LINK, false)?;
    let (status, _) = test_get_page(runtime, routes_state, "signup", query.as_str())?;
    expect(status).to_equal(StatusCode::NOT_FOUND)?;

    // Unverified users are limited by `maxPending`.
    let cond = UserListQueryCond {
        verified_at: Some(false),
        ..Default::default()
    };
    let pending = match runtime.block_on(async { model.user().count(&cond).await }) {
        Err(e) => return Err(format!("count user error: {}", e)),
        Ok(count) => count,
    };
    let sign_up = SignUp {
        enabled: Some(true),
        expires: Some(3600),
        max_pending: Some(pending + 1),
        ip_max_attempts: Some(0),
        ..Default::default()
    };
    let pending_state = new_signup_state(runtime, state, sign_up)?;
    let (status, body) = test_get_page(runtime, &pending_state, "login", query.as_str())?;
    expect(status).to_equal(StatusCode::OK)?;
    // The link carries the encoded login state.
    let link_query = match body.find(SIGN_UP_LINK) {
        None => return Err("no sign-up link in the login page".to_string()),
        Some(i) => {
            let link = &body[i + SIGN_UP_LINK.len() - "state=".len()..];
            match link.find('"') {
                None => return Err("unterminated sign-up link".to_string()),
                Some(end) => link[..end].to_string(),
            }
        }
    };
    let (status, body) = test_get_page(runtime, &pending_state, "signup", link_query.as_str())?;
    expect(status).to_equal(StatusCode::OK)?;
    expect_contains(&body, "name=\"confirm\"", true)?;
    expect_contains(
        &body,
        format!("/auth/oauth2/login?{}", link_query).as_str(),
        true,
    )?;
    let (status, _) = test_get_page(runtime, &pending_state, "signup", "state=")?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;

    let signup = |state: &routes::State, form: (&str, &str, &str), login_state: &str| {
        test_post_signup(
            runtime,
            state,
            &[
                ("account", form.0),
                ("password", form.1),
                ("confirm", form.2),
                ("name", "Sign Up"),
                ("state", login_state),
            ],
            "192.0.2.1:1234",
            false,
        )
    };
    let (status, _) = signup(&pending_state, ("signup1", "pass", "pass"), "")?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    let ls = login_state.as_str();
    for (form, error) in [
        (("-bad", "pass", "pass"), "The account must be"),
        (("signup1", "", ""), "The password must not be empty"),
        (("signup1", "pass", "pass2"), "The passwords do not match"),
        (("USER", "pass", "pass"), "The account already exists"),
    ] {
        let (status, body) = signup(&pending_state, form, ls)?;
        expect(status).to_equal(StatusCode::BAD_REQUEST)?;
        expect_contains(&body, error, true)?;
    }
    let (status, body) = signup(&pending_state, ("SignUp1", "pass", "pass"), ls)?;
    expect(status).to_equal(StatusCode::OK)?;
    expect_contains(&body, "Please wait for an administrator", true)?;
    let user = get_user(runtime, routes_state, "signup1")?;
    expect(user.verified_at.is_none()).to_equal(true)?;
    let expired_at = match user.expired_at {
        None => return Err("unverified user without expired_at".to_string()),
        Some(expired_at) => expired_at,
    };
    let expires = expired_at.duration_since(Timestamp::now()).as_secs();
    if expires <= 3500 || expires > 3600 {
        return Err(format!("unexpected expiration: {} seconds", expires));
    }
    expect(user.roles.len()).to_equal(0)?;
    expect(user.name.as_str()).to_equal("Sign Up")?;
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        ("signup1", "pass"),
        StatusCode::BAD_REQUEST,
        INVALID_AUTH,
    )?;
    let (status, body) = signup(&pending_state, ("signup2", "pass", "pass"), ls)?;
    expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    expect_contains(&body, TOO_MANY_PENDING, true)?;

    // Verified users can log in immediately.
    let sign_up = SignUp {
        enabled: Some(true),
        auto_verify: Some(true),
        max_pending: Some(pending),
        ip_max_attempts: Some(0),
        ..Default::default()
    };
    let verify_state = new_signup_state(runtime, state, sign_up)?;
    let (status, body) = signup(&verify_state, ("signup2", "pass", "pass"), ls)?;
    expect(status).to_equal(StatusCode::OK)?;
    expect_contains(&body, "Please log in", true)?;
    let user = get_user(runtime, routes_state, "signup2")?;
    expect(user.verified_at.is_some()).to_equal(true)?;
    expect(user.expired_at.is_none()).to_equal(true)?;
    test_post_login(
        runtime,
        routes_state,
        Some(&params),
        None,
        (" signup2 ", "pass"),
        StatusCode::FOUND,
        "",
    )?;

    // JSON responses for programs.
    let signup_json = |state: &routes::State, account: &str, confirm: &str| {
        let form = [
            ("account", account),
            ("password", "pass"),
            ("confirm", confirm),
            ("state", ls),
        ];
        let (status, body) = test_post_signup(runtime, state, &form, "192.0.2.1:1234", true)?;
        match serde_json::from_str::<serde_json::Value>(body.as_str()) {
            Err(e) => Err(format!("JSON body error: {}, body: {}", e, body)),
            Ok(body) => Ok((status, body)),
        }
    };
    let (status, body) = signup_json(&verify_state, " SignUp3\t", "pass")?;
    expect(status).to_equal(StatusCode::OK)?;
    expect(body["data"]["verified"].as_bool()).to_equal(Some(true))?;
    let user = get_user(runtime, routes_state, "signup3")?;
    expect(body["data"]["userId"].as_str()).to_equal(Some(user.user_id.as_str()))?;
    let (status, body) = signup_json(&verify_state, "signup4", "pass2")?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    expect(body["error"].as_str()).to_equal(Some(INVALID_REQUEST))?;
    expect(body["error_description"].as_str()).to_equal(Some("The passwords do not match."))?;
    let (status, body) = signup_json(&pending_state, "signup4", "pass")?;
    expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    expect(body["error"].as_str()).to_equal(Some("temporarily_unavailable"))?;
    let sign_up = SignUp {
        enabled: Some(true),
        ..Default::default()
    };
    let unverified_state = new_signup_state(runtime, state, sign_up)?;
    let (status, body) = signup_json(&unverified_state, "signup4", "pass")?;
    expect(status).to_equal(StatusCode::OK)?;
    expect(body["data"]["verified"].as_bool()).to_equal(Some(false))?;
    let expires = match get_user(runtime, routes_state, "signup4")?.expired_at {
        None => return Err("unverified user without expired_at".to_string()),
        Some(expired_at) => expired_at.duration_since(Timestamp::now()).as_secs(),
    };
    if expires <= 3500 || expires > 3600 {
        return Err(format!(
            "unexpected default expiration: {} seconds",
            expires
        ));
    }

    // Missing form fields.
    let form = [("account", "signup5"), ("password", "pass"), ("state", ls)];
    let (status, _) = test_post_signup(runtime, &verify_state, &form, "192.0.2.1:1234", false)?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;

    // The expiration time overflows.
    let sign_up = SignUp {
        enabled: Some(true),
        expires: Some(u64::MAX),
        ..Default::default()
    };
    let overflow_state = new_signup_state(runtime, state, sign_up)?;
    let (status, _) = signup(&overflow_state, ("signup5", "pass", "pass"), ls)?;
    expect(status).to_equal(StatusCode::INTERNAL_SERVER_ERROR)?;

    // Template rendering errors.
    let template_path = std::env::temp_dir().join("signup-error.html");
    if let Err(e) = std::fs::write(template_path.as_path(), "{{ scope_path | abs }}") {
        return Err(format!("write template error: {}", e));
    }
    let conf = Config {
        templates: Some(HashMap::from([(
            "signup".to_string(),
            template_path.to_str().unwrap().to_string(),
        )])),
        sign_up: Some(SignUp {
            enabled: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    };
    let template_state = new_routes_state_conf(runtime, state, conf)?;
    let (status, _) = test_get_page(runtime, &template_state, "signup", query.as_str())?;
    let _ = std::fs::remove_file(template_path.as_path());
    expect(status).to_equal(StatusCode::SERVICE_UNAVAILABLE)?;

    for user_id in ["signup1", "signup2", "signup3", "signup4"] {
        let user = get_user(runtime, routes_state, user_id)?;
        if let Err(e) = runtime.block_on(async { model.user().del(&user.user_id).await }) {
            return Err(format!("delete user error: {}", e));
        }
    }
    Ok(())
}

/// Test limits of `POST /oauth2/signup`.
pub fn signup_limit(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();

    let params = request::GetAuthRequest {
        response_type: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: "public".to_string(),
        scope: None,
        state: None,
        code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
        code_challenge_method: Some("S256".to_string()),
    };
    let login_state = serde_urlencoded::to_string(&params).unwrap();
    let signup = |state: &routes::State, peer: &str| {
        let form = [
            ("account", "-bad"),
            ("password", "pass"),
            ("confirm", "pass"),
            ("state", login_state.as_str()),
        ];
        test_post_signup(runtime, state, &form, peer, false)
    };

    // One IP address.
    let sign_up = SignUp {
        enabled: Some(true),
        ip_max_attempts: Some(2),
        max_attempts: Some(0),
        ..Default::default()
    };
    let ip_state = new_signup_state(runtime, state, sign_up)?;
    for _ in 0..2 {
        let (status, _) = signup(&ip_state, "192.0.2.1:1234")?;
        expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    }
    let (status, body) = signup(&ip_state, "192.0.2.1:1235")?;
    expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)?;
    expect_contains(&body, TOO_MANY_ATTEMPTS, true)?;
    let (status, _) = signup(&ip_state, "192.0.2.2:1234")?;
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;

    // All IP addresses.
    let sign_up = SignUp {
        enabled: Some(true),
        ip_max_attempts: Some(0),
        max_attempts: Some(2),
        ..Default::default()
    };
    let all_state = new_signup_state(runtime, state, sign_up)?;
    for peer in ["192.0.2.1:1234", "192.0.2.2:1234"] {
        let (status, _) = signup(&all_state, peer)?;
        expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    }
    let (status, _) = signup(&all_state, "192.0.2.3:1234")?;
    expect(status).to_equal(StatusCode::TOO_MANY_REQUESTS)
}

pub fn post_token(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_post_token(
        runtime,
        routes_state,
        None,
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "type".to_string(),
        code: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("public".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        UNSUPPORTED_GRANT_TYPE,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("public".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "public".to_string(),
        redirect_uri: "uri".to_string(),
        client_id: Some("public".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: None,
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("id".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("private".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("public".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::OK,
        "",
    )?;

    // The code verifier is required and must match the code challenge.
    let wrong_verifier = format!("{}x", &crate::TEST_CODE_VERIFIER[1..]);
    for verifier in [None, Some(wrong_verifier.as_str())] {
        let mut params = request::PostTokenRequest {
            grant_type: "authorization_code".to_string(),
            code: "public".to_string(),
            redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
            client_id: Some("public".to_string()),
            code_verifier: verifier.map(|v| v.to_string()),
        };
        test_post_token(
            runtime,
            routes_state,
            Some(&mut params),
            None,
            StatusCode::BAD_REQUEST,
            INVALID_REQUEST,
        )?;
    }
    // Confidential clients also need PKCE.
    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "private".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: None,
        code_verifier: None,
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "type".to_string(),
        code: "private".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: None,
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::BAD_REQUEST,
        UNSUPPORTED_GRANT_TYPE,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "code".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: None,
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "private".to_string(),
        redirect_uri: "uri".to_string(),
        client_id: None,
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "private".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: None,
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "private".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("id".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "private".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("public".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_GRANT,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "private".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("private".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "private".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: None,
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::OK,
        "",
    )?;

    Ok(())
}

pub fn post_token_client(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_post_token_client(
        runtime,
        routes_state,
        None,
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    test_post_token_client(
        runtime,
        routes_state,
        None,
        Some("Basic dGVzdDo="), // test:
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    test_post_token_client(
        runtime,
        routes_state,
        None,
        Some("Basic cHJpdmF0ZTo="), // private:
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    test_post_token_client(
        runtime,
        routes_state,
        None,
        Some("Basic cHVibGljOg=="), // public:
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    test_post_token_client(
        runtime,
        routes_state,
        None,
        Some("Basic cHJpdmF0ZTpwcml2YXQ="), // private:privat
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    test_post_token_client(
        runtime,
        routes_state,
        None,
        Some("Basic bm8tcmVkaXJlY3Q6bm8tcmVkaXJlY3Q="), // no-redirect:no-redirect
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    test_post_token_client(
        runtime,
        routes_state,
        None,
        Some("Basic YmFkLXJlZGlyZWN0OmJhZC1yZWRpcmVjdA=="), // bad-redirect:bad-redirect
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    test_post_token_client(
        runtime,
        routes_state,
        None,
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::OK,
        "",
    )?;

    Ok(())
}

pub fn post_refresh(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_post_refresh(
        runtime,
        routes_state,
        None,
        None,
        StatusCode::BAD_REQUEST,
        INVALID_REQUEST,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "type".to_string(),
        refresh_token: "public".to_string(),
        scope: Some("scope".to_string()),
        client_id: Some("public".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        UNSUPPORTED_GRANT_TYPE,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "token".to_string(),
        scope: Some("scope".to_string()),
        client_id: Some("public".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_GRANT,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "public".to_string(),
        scope: None,
        client_id: None,
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::OK,
        "",
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "public".to_string(),
        scope: Some("scope".to_string()),
        client_id: None,
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_SCOPE,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "public".to_string(),
        scope: None,
        client_id: Some("id".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::OK,
        "",
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "public".to_string(),
        scope: None,
        client_id: Some("private".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::OK,
        "",
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "public".to_string(),
        scope: None,
        client_id: Some("public".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::OK,
        "",
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "type".to_string(),
        refresh_token: "private".to_string(),
        scope: Some("scope1".to_string()),
        client_id: Some("private".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        UNSUPPORTED_GRANT_TYPE,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "token".to_string(),
        scope: Some("scope1".to_string()),
        client_id: Some("public".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::BAD_REQUEST,
        INVALID_GRANT,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "private".to_string(),
        scope: None,
        client_id: None,
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "private".to_string(),
        scope: Some("scope1".to_string()),
        client_id: None,
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "private".to_string(),
        scope: None,
        client_id: Some("id".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "private".to_string(),
        scope: None,
        client_id: Some("public".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "private".to_string(),
        scope: None,
        client_id: Some("private".to_string()),
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::UNAUTHORIZED,
        INVALID_CLIENT,
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "private".to_string(),
        scope: None,
        client_id: None,
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::OK,
        "",
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "private".to_string(),
        scope: Some("scope1".to_string()),
        client_id: None,
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::OK,
        "",
    )?;

    let mut params = request::PostRefreshRequest {
        grant_type: "refresh_token".to_string(),
        refresh_token: "private".to_string(),
        scope: Some("scope3".to_string()),
        client_id: None,
    };
    test_post_refresh(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::BAD_REQUEST,
        INVALID_SCOPE,
    )?;

    Ok(())
}

pub fn middleware_api_scope(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let model = state.routes_state.as_ref().unwrap().model.clone();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let mut params = request::PostTokenRequest {
        grant_type: "authorization_code".to_string(),
        code: "public".to_string(),
        redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
        client_id: Some("public".to_string()),
        code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
    };
    let public_token = test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        None,
        StatusCode::OK,
        "",
    )?;
    let public_token = match public_token {
        None => return Err("get no public token".to_string()),
        Some(token) => token.access_token,
    };
    params.code = "private".to_string();
    params.client_id = None;
    let private_token = test_post_token(
        runtime,
        routes_state,
        Some(&mut params),
        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
        StatusCode::OK,
        "",
    )?;
    let private_token = match private_token {
        None => return Err("get no private token".to_string()),
        Some(token) => token.access_token,
    };

    let mut role_scopes_root: HashMap<Method, RoleScopeType> = HashMap::new();
    role_scopes_root.insert(Method::GET, (vec![], vec![]));
    role_scopes_root.insert(Method::POST, (vec![], vec!["scope1".to_string()]));
    let app = Router::new()
        .route("/", routing::get(dummy_handler).post(dummy_handler))
        .layer(AuthService::new(&model, role_scopes_root));
    let server = TestServer::new(app);

    let req = server.get("/");
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::BAD_REQUEST {
        let body = resp.text();
        return Err(format!("public case status {}, body: {:?}", status, body));
    }
    let req = server.get("/").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", public_token).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        let body = resp.text();
        return Err(format!("public case status {}, body: {:?}", status, body));
    }
    let req = server.post("/").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", public_token).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::FORBIDDEN {
        let body = resp.text();
        return Err(format!("public case status {}, body: {:?}", status, body));
    }

    let req = server.get("/").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", private_token).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        let body = resp.text();
        return Err(format!("private case status {}, body: {:?}", status, body));
    }
    let req = server.post("/").add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", private_token).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        let body = resp.text();
        return Err(format!("private case status {}, body: {:?}", status, body));
    }

    Ok(())
}

fn test_get_auth(
    runtime: &Runtime,
    state: &routes::State,
    params: Option<&request::GetAuthRequest>,
    expect_status: StatusCode,
    expect_error: &str,
) -> Result<(), String> {
    let app = Router::new().merge(routes::new_service(&state));
    let server = TestServer::new(app);

    let req = server.get("/auth/oauth2/auth").add_query_params(&params);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != expect_status {
        return Err(format!(
            "get auth response not {}, {}",
            expect_status, status
        ));
    }
    match status {
        StatusCode::FOUND => {
            let location = read_location(&resp)?;
            match location.query() {
                None => return Err("302 with no query content".to_string()),
                Some(query) => {
                    if let Ok(resp) = serde_urlencoded::from_str::<OAuth2Error>(query) {
                        if !location.as_str().starts_with(crate::TEST_REDIRECT_URI) {
                            return Err(format!("redirect wrong URI: {}", location.as_str()));
                        } else if resp.error == expect_error {
                            return Ok(());
                        }
                    } else if let Ok(resp) =
                        serde_urlencoded::from_str::<request::GetLoginRequest>(query)
                    {
                        if let Ok(resp) = serde_urlencoded::from_str::<request::GetAuthRequest>(
                            resp.state.as_str(),
                        ) {
                            expect(resp.response_type.as_str())
                                .to_equal(params.unwrap().response_type.as_str())?;
                            expect(resp.client_id.as_str())
                                .to_equal(params.unwrap().client_id.as_str())?;
                            expect(resp.redirect_uri.as_str())
                                .to_equal(params.unwrap().redirect_uri.as_str())?;
                            expect(resp.scope.as_deref())
                                .to_equal(params.unwrap().scope.as_deref())?;
                            expect(resp.state.as_deref())
                                .to_equal(params.unwrap().state.as_deref())?;
                            return Ok(());
                        }
                    }
                    return Err(format!("unexpected 302 query: {}", query));
                }
            }
        }
        StatusCode::BAD_REQUEST => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 400 error: {}", body.error.as_str()));
            }
            return Ok(());
        }
        _ => return Err(format!("unexpect status code: {}", status)),
    }
}

fn test_get_login(
    runtime: &Runtime,
    state: &routes::State,
    params: Option<&request::GetAuthRequest>,
    params_raw: Option<&str>,
    expect_status: StatusCode,
    expect_error: &str,
) -> Result<(), String> {
    let app = Router::new().merge(routes::new_service(&state));
    let server = TestServer::new(app);

    let mut req = server.get("/auth/oauth2/login");
    match params {
        None => {
            if let Some(raw) = params_raw {
                req = req.add_query_param("state", raw);
            }
        }
        Some(params) => {
            req = req.add_query_params(&request::GetLoginRequest {
                state: serde_urlencoded::to_string(params).unwrap(),
            });
        }
    };
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != expect_status {
        return Err(format!(
            "get login response not {}, {}",
            expect_status, status
        ));
    }
    match status {
        StatusCode::OK => return Ok(()),
        StatusCode::FOUND => {
            let location = read_location(&resp)?;
            match location.query() {
                None => return Err("302 with no query content".to_string()),
                Some(query) => {
                    if let Ok(resp) = serde_urlencoded::from_str::<OAuth2Error>(query) {
                        if !location.as_str().starts_with(crate::TEST_REDIRECT_URI) {
                            return Err(format!("redirect wrong URI: {}", location.as_str()));
                        } else if resp.error == expect_error {
                            return Ok(());
                        }
                    } else if let Ok(resp) =
                        serde_urlencoded::from_str::<request::GetLoginRequest>(query)
                    {
                        if let Ok(resp) = serde_urlencoded::from_str::<request::GetAuthRequest>(
                            resp.state.as_str(),
                        ) {
                            expect(resp.response_type.as_str())
                                .to_equal(params.unwrap().response_type.as_str())?;
                            expect(resp.client_id.as_str())
                                .to_equal(params.unwrap().client_id.as_str())?;
                            expect(resp.redirect_uri.as_str())
                                .to_equal(params.unwrap().redirect_uri.as_str())?;
                            expect(resp.scope.as_deref())
                                .to_equal(params.unwrap().scope.as_deref())?;
                            expect(resp.state.as_deref())
                                .to_equal(params.unwrap().state.as_deref())?;
                            return Ok(());
                        }
                    }
                    return Err(format!("unexpected 302 query: {}", query));
                }
            }
        }
        StatusCode::BAD_REQUEST => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 400 error: {}", body.error.as_str()));
            }
            return Ok(());
        }
        _ => return Err(format!("unexpect status code: {}", status)),
    }
}

// Returns session ID if success.
fn test_post_login(
    runtime: &Runtime,
    state: &routes::State,
    params: Option<&request::GetAuthRequest>,
    params_raw: Option<&str>,
    auth: (&str, &str),
    expect_status: StatusCode,
    expect_error: &str,
) -> Result<Option<String>, String> {
    let app = Router::new().merge(routes::new_service(&state));
    let server = TestServer::new(app);

    let uri = "/auth/oauth2/login";
    let req = match params {
        None => match params_raw {
            None => server.post(uri),
            Some(raw) => server.post(uri).form(&request::PostLoginRequest {
                account: auth.0.to_string(),
                password: auth.1.to_string(),
                state: raw.to_string(),
            }),
        },
        Some(params) => server.post(uri).form(&request::PostLoginRequest {
            account: auth.0.to_string(),
            password: auth.1.to_string(),
            state: serde_urlencoded::to_string(params).unwrap(),
        }),
    };
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != expect_status {
        return Err(format!(
            "post login response not {}, {}",
            expect_status, status
        ));
    }
    match status {
        StatusCode::FOUND => {
            let location = read_location(&resp)?;
            match location.query() {
                None => return Err("302 with no query content".to_string()),
                Some(query) => {
                    if let Ok(resp) = serde_urlencoded::from_str::<OAuth2Error>(query) {
                        if !location.as_str().starts_with(crate::TEST_REDIRECT_URI) {
                            return Err(format!("redirect wrong URI: {}", location.as_str()));
                        } else if resp.error == expect_error {
                            return Ok(None);
                        }
                    } else if let Ok(resp) =
                        serde_urlencoded::from_str::<request::GetAuthorizeRequest>(query)
                    {
                        expect(resp.response_type.as_str())
                            .to_equal(params.unwrap().response_type.as_str())?;
                        expect(resp.client_id.as_str())
                            .to_equal(params.unwrap().client_id.as_str())?;
                        expect(resp.redirect_uri.as_str())
                            .to_equal(params.unwrap().redirect_uri.as_str())?;
                        expect(resp.scope.as_deref()).to_equal(params.unwrap().scope.as_deref())?;
                        expect(resp.state.as_deref()).to_equal(params.unwrap().state.as_deref())?;
                        expect(resp.session_id.len()).to_not_equal(0)?;
                        return Ok(Some(resp.session_id));
                    }
                    return Err(format!("unexpected 302 query: {}", query));
                }
            }
        }
        StatusCode::BAD_REQUEST => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 400 error: {}", body.error.as_str()));
            }
            return Ok(None);
        }
        StatusCode::TOO_MANY_REQUESTS => {
            if !resp.text().contains(expect_error) {
                return Err(format!("unexpected 429 page: {}", resp.text()));
            }
            return Ok(None);
        }
        _ => return Err(format!("unexpect status code: {}", status)),
    }
}

/// To post login with the peer address and `X-Forwarded-For`, and returns the status code.
fn test_post_login_from(
    runtime: &Runtime,
    state: &routes::State,
    params: &request::GetAuthRequest,
    auth: (&str, &str),
    peer: &str,
    forwarded_for: Option<&str>,
) -> Result<StatusCode, String> {
    let app = Router::new().merge(routes::new_service(&state));
    let body = serde_urlencoded::to_string(&request::PostLoginRequest {
        account: auth.0.to_string(),
        password: auth.1.to_string(),
        state: serde_urlencoded::to_string(params).unwrap(),
    })
    .unwrap();
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/auth/oauth2/login")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    if let Some(value) = forwarded_for {
        builder = builder.header("x-forwarded-for", value);
    }
    let req = match builder.body(Body::from(body)) {
        Err(e) => return Err(format!("build request error: {}", e)),
        Ok(req) => req,
    };
    match runtime.block_on(async { app.oneshot(req).await }) {
        Err(e) => Err(format!("post login error: {}", e)),
        Ok(resp) => Ok(resp.status()),
    }
}

fn test_get_authorize(
    runtime: &Runtime,
    state: &routes::State,
    params: Option<&request::GetAuthorizeRequest>,
    expect_status: StatusCode,
    expect_error: &str,
) -> Result<(), String> {
    let app = Router::new().merge(routes::new_service(&state));
    let server = TestServer::new(app);

    let req = server
        .get("/auth/oauth2/authorize")
        .add_query_params(&params);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != expect_status {
        return Err(format!(
            "get authorize response not {}, {}",
            expect_status, status
        ));
    }
    match status {
        StatusCode::OK => return Ok(()),
        StatusCode::FOUND => {
            let location = read_location(&resp)?;
            match location.query() {
                None => return Err("302 with no query content".to_string()),
                Some(query) => {
                    if let Ok(resp) = serde_urlencoded::from_str::<OAuth2Error>(query) {
                        if !location.as_str().starts_with(crate::TEST_REDIRECT_URI) {
                            return Err(format!("redirect wrong URI: {}", location.as_str()));
                        } else if resp.error == expect_error {
                            return Ok(());
                        }
                    }
                    return Err(format!("unexpected 302 query: {}", query));
                }
            }
        }
        StatusCode::BAD_REQUEST => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 400 error: {}", body.error.as_str()));
            }
            return Ok(());
        }
        _ => return Err(format!("unexpect status code: {}", status)),
    }
}

fn test_post_authorize(
    runtime: &Runtime,
    state: &routes::State,
    params: Option<&request::PostAuthorizeRequest>,
    expect_status: StatusCode,
    expect_error: &str,
) -> Result<Option<String>, String> {
    let app = Router::new().merge(routes::new_service(&state));
    let server = TestServer::new(app);

    let req = server.post("/auth/oauth2/authorize").form(&params);
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != expect_status {
        return Err(format!(
            "post authorize response not {}, {}",
            expect_status, status
        ));
    }
    match status {
        StatusCode::OK => return Ok(None),
        StatusCode::FOUND => {
            let location = read_location(&resp)?;
            match location.query() {
                None => return Err("302 with no query content".to_string()),
                Some(query) => {
                    if let Ok(resp) = serde_urlencoded::from_str::<OAuth2Error>(query) {
                        if !location.as_str().starts_with(crate::TEST_REDIRECT_URI) {
                            return Err(format!("redirect wrong URI: {}", location.as_str()));
                        } else if resp.error == expect_error {
                            return Ok(None);
                        }
                    } else if let Ok(resp) =
                        serde_urlencoded::from_str::<response::PostAuthorizeLocation>(query)
                    {
                        if !location.as_str().starts_with(crate::TEST_REDIRECT_URI) {
                            return Err(format!("redirect wrong URI: {}", location.as_str()));
                        } else if resp.code.len() == 0 {
                            return Err("code length zero".to_string());
                        }
                        if let Some(state) = params.as_ref().unwrap().state.as_ref() {
                            if resp.state.is_none()
                                || state.as_str() != resp.state.as_ref().unwrap().as_str()
                            {
                                return Err(format!(
                                    "state error, org: {}, found: {}",
                                    state.as_str(),
                                    resp.state.as_ref().unwrap().as_str()
                                ));
                            }
                        }
                        return Ok(Some(resp.code));
                    }
                    return Err(format!("unexpected 302 query: {}", query));
                }
            }
        }
        StatusCode::BAD_REQUEST => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 400 error: {}", body.error.as_str()));
            }
            return Ok(None);
        }
        _ => return Err(format!("unexpect status code: {}", status)),
    }
}

fn test_post_token(
    runtime: &Runtime,
    state: &routes::State,
    params: Option<&mut request::PostTokenRequest>,
    auth_header: Option<&str>,
    expect_status: StatusCode,
    expect_error: &str,
) -> Result<Option<response::AccessToken>, String> {
    let app = Router::new().merge(routes::new_service(&state));
    let server = TestServer::new(app);

    let req = match params {
        None => server.post("/auth/oauth2/token"),
        Some(params) => {
            if params.code.as_str() == "public" || params.code.as_str() == "private" {
                // The login session is bound to the client, so log in with the same client.
                let mut auth_params = request::GetAuthRequest {
                    response_type: "code".to_string(),
                    redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
                    client_id: "public".to_string(),
                    scope: None,
                    state: None,
                    code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
                    code_challenge_method: Some("S256".to_string()),
                };
                if params.code.as_str() == "private" {
                    auth_params.client_id = "private".to_string();
                    auth_params.scope = Some("scope1".to_string());
                }
                let session_id = match test_post_login(
                    runtime,
                    state,
                    Some(&auth_params),
                    None,
                    ("user", "user"),
                    StatusCode::FOUND,
                    "",
                )? {
                    None => return Err("get no session ID".to_string()),
                    Some(session_id) => session_id,
                };

                let mut body = request::PostAuthorizeRequest {
                    response_type: "code".to_string(),
                    client_id: "public".to_string(),
                    redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
                    scope: None,
                    state: None,
                    session_id: session_id.to_string(),
                    allow: Some(ALLOW_VALUE.to_string()),
                    code_challenge: Some(crate::TEST_CODE_CHALLENGE.to_string()),
                    code_challenge_method: Some("S256".to_string()),
                };
                if params.code.as_str() == "private" {
                    body.client_id = "private".to_string();
                    body.scope = Some("scope1".to_string());
                }
                params.code =
                    test_post_authorize(runtime, state, Some(&body), StatusCode::FOUND, "")?
                        .unwrap();
            }
            match auth_header {
                None => server.post("/auth/oauth2/token").form(params),
                Some(header) => server
                    .post("/auth/oauth2/token")
                    .add_header(
                        header::AUTHORIZATION,
                        HeaderValue::from_str(header).unwrap(),
                    )
                    .form(params),
            }
        }
    };
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != expect_status {
        return Err(format!(
            "post token response not {}, {}",
            expect_status, status
        ));
    }
    match status {
        StatusCode::OK => {
            let body: response::AccessToken = resp.json();
            if body.access_token.len() == 0 {
                return Err("access token empty".to_string());
            } else if body.refresh_token.len() == 0 {
                return Err("refresh token empty".to_string());
            } else if body.token_type.to_lowercase().as_str() != "bearer" {
                return Err(format!("wrong token type: {}", body.token_type.as_str()));
            } else if body.expires_in == 0 {
                return Err("expires_in zero".to_string());
            }
            return Ok(Some(body));
        }
        StatusCode::BAD_REQUEST => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 400 error: {}", body.error.as_str()));
            }
            return Ok(None);
        }
        StatusCode::UNAUTHORIZED => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 401 error: {}", body.error.as_str()));
            }
            return Ok(None);
        }
        _ => return Err(format!("unexpect status code: {}", status)),
    }
}

fn test_post_token_client(
    runtime: &Runtime,
    state: &routes::State,
    scope: Option<&str>,
    auth_header: Option<&str>,
    expect_status: StatusCode,
    expect_error: &str,
) -> Result<Option<response::ClientAccessToken>, String> {
    let app = Router::new().merge(routes::new_service(&state));
    let server = TestServer::new(app);

    let params = request::PostTokenClientRequest {
        grant_type: "client_credentials".to_string(),
        scope: match scope {
            None => None,
            Some(scope) => Some(scope.to_string()),
        },
    };
    let req = match auth_header {
        None => server.post("/auth/oauth2/token").form(&params),
        Some(header) => server
            .post("/auth/oauth2/token")
            .add_header(
                header::AUTHORIZATION,
                HeaderValue::from_str(header).unwrap(),
            )
            .form(&params),
    };
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != expect_status {
        return Err(format!(
            "post token response not {}, {}",
            expect_status, status
        ));
    }
    match status {
        StatusCode::OK => {
            let body: response::ClientAccessToken = resp.json();
            if body.access_token.len() == 0 {
                return Err("access token empty".to_string());
            } else if body.refresh_token.is_some() {
                // RFC 6749 section 4.4.3.
                return Err("should not have refresh token".to_string());
            } else if body.token_type.to_lowercase().as_str() != "bearer" {
                return Err(format!("wrong token type: {}", body.token_type.as_str()));
            } else if body.expires_in == 0 {
                return Err("expires_in zero".to_string());
            }
            return Ok(Some(body));
        }
        StatusCode::BAD_REQUEST => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 400 error: {}", body.error.as_str()));
            }
            return Ok(None);
        }
        StatusCode::UNAUTHORIZED => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 401 error: {}", body.error.as_str()));
            }
            return Ok(None);
        }
        _ => return Err(format!("unexpect status code: {}", status)),
    }
}

fn test_post_refresh(
    runtime: &Runtime,
    state: &routes::State,
    params: Option<&mut request::PostRefreshRequest>,
    auth_header: Option<&str>,
    expect_status: StatusCode,
    expect_error: &str,
) -> Result<Option<response::AccessToken>, String> {
    let app = Router::new().merge(routes::new_service(&state));
    let server = TestServer::new(app);

    let req = match params {
        None => server.post("/auth/oauth2/refresh"),
        Some(params) => {
            if params.refresh_token.as_str() == "public"
                || params.refresh_token.as_str() == "private"
            {
                let mut body = request::PostTokenRequest {
                    grant_type: "authorization_code".to_string(),
                    code: params.refresh_token.clone(),
                    redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
                    client_id: None,
                    code_verifier: Some(crate::TEST_CODE_VERIFIER.to_string()),
                };
                if params.refresh_token.as_str() == "public" {
                    body.code = "public".to_string();
                    body.client_id = Some("public".to_string());
                    params.refresh_token =
                        test_post_token(runtime, state, Some(&mut body), None, StatusCode::OK, "")?
                            .unwrap()
                            .refresh_token;
                } else {
                    body.code = "private".to_string();
                    params.refresh_token = test_post_token(
                        runtime,
                        state,
                        Some(&mut body),
                        Some("Basic cHJpdmF0ZTpwcml2YXRl"),
                        StatusCode::OK,
                        "",
                    )?
                    .unwrap()
                    .refresh_token;
                }
            }
            match auth_header {
                None => server.post("/auth/oauth2/refresh").form(params),
                Some(header) => server
                    .post("/auth/oauth2/refresh")
                    .add_header(
                        header::AUTHORIZATION,
                        HeaderValue::from_str(header).unwrap(),
                    )
                    .form(params),
            }
        }
    };
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != expect_status {
        return Err(format!(
            "post refresh response not {}, {}",
            expect_status, status
        ));
    }
    match status {
        StatusCode::OK => {
            let body: response::AccessToken = resp.json();
            if body.access_token.len() == 0 {
                return Err("access token empty".to_string());
            } else if body.refresh_token.len() == 0 {
                return Err("refresh token empty".to_string());
            } else if body.token_type.to_lowercase().as_str() != "bearer" {
                return Err(format!("wrong token type: {}", body.token_type.as_str()));
            } else if body.expires_in == 0 {
                return Err("expires_in zero".to_string());
            }
            return Ok(Some(body));
        }
        StatusCode::BAD_REQUEST => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 400 error: {}", body.error.as_str()));
            }
            return Ok(None);
        }
        StatusCode::UNAUTHORIZED => {
            let body: OAuth2Error = resp.json();
            if body.error.as_str() != expect_error {
                return Err(format!("unexpected 401 error: {}", body.error.as_str()));
            }
            return Ok(None);
        }
        _ => return Err(format!("unexpect status code: {}", status)),
    }
}

/// To create another route state with the same database and the specified login configuration.
fn new_routes_state(
    runtime: &Runtime,
    state: &TestState,
    login: Login,
) -> Result<routes::State, String> {
    let conf = Config {
        login: Some(login),
        ..Default::default()
    };
    new_routes_state_conf(runtime, state, conf)
}

fn new_signup_state(
    runtime: &Runtime,
    state: &TestState,
    sign_up: SignUp,
) -> Result<routes::State, String> {
    let conf = Config {
        sign_up: Some(sign_up),
        ..Default::default()
    };
    new_routes_state_conf(runtime, state, conf)
}

fn new_routes_state_conf(
    runtime: &Runtime,
    state: &TestState,
    conf: Config,
) -> Result<routes::State, String> {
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
        ..conf
    };
    match runtime.block_on(async { routes::new_state("/auth", &conf).await }) {
        Err(e) => Err(format!("create route state error: {}", e)),
        Ok(state) => Ok(state),
    }
}

/// Returns the status code and the body of `GET /auth/oauth2/{page}?{query}`.
fn test_get_page(
    runtime: &Runtime,
    state: &routes::State,
    page: &str,
    query: &str,
) -> Result<(StatusCode, String), String> {
    let app = Router::new().merge(routes::new_service(&state));
    let req = match Request::builder()
        .method(Method::GET)
        .uri(format!("/auth/oauth2/{}?{}", page, query))
        .body(Body::empty())
    {
        Err(e) => return Err(format!("build request error: {}", e)),
        Ok(req) => req,
    };
    read_response(runtime, app, req)
}

/// Returns the status code and the body of `POST /auth/oauth2/signup`.
fn test_post_signup(
    runtime: &Runtime,
    state: &routes::State,
    form: &[(&str, &str)],
    peer: &str,
    json: bool,
) -> Result<(StatusCode, String), String> {
    let app = Router::new().merge(routes::new_service(&state));
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/auth/oauth2/signup")
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .extension(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    if json {
        builder = builder.header(header::ACCEPT, "application/json, text/plain");
    }
    let req = match builder.body(Body::from(serde_urlencoded::to_string(form).unwrap())) {
        Err(e) => return Err(format!("build request error: {}", e)),
        Ok(req) => req,
    };
    read_response(runtime, app, req)
}

fn read_response(
    runtime: &Runtime,
    app: Router,
    req: Request,
) -> Result<(StatusCode, String), String> {
    runtime.block_on(async {
        let resp = match app.oneshot(req).await {
            Err(e) => return Err(format!("request error: {}", e)),
            Ok(resp) => resp,
        };
        let status = resp.status();
        match axum::body::to_bytes(resp.into_body(), usize::MAX).await {
            Err(e) => Err(format!("read body error: {}", e)),
            Ok(body) => Ok((status, String::from_utf8_lossy(&body).to_string())),
        }
    })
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

/// To check whether the page contains the text.
fn expect_contains(body: &str, text: &str, contains: bool) -> Result<(), String> {
    match body.contains(text) == contains {
        false => Err(format!(
            "contains {} not {}, body: {}",
            text, contains, body
        )),
        true => Ok(()),
    }
}

async fn dummy_handler() -> impl IntoResponse {
    StatusCode::NO_CONTENT
}

/// Test `POST /oauth2/token` with invalid Basic Authorization headers.
pub fn post_token_basic_auth(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let app = Router::new().merge(routes::new_service(&routes_state));
    let server = TestServer::new(app);
    let params = request::PostTokenClientRequest {
        grant_type: "client_credentials".to_string(),
        scope: None,
    };
    let basic = HeaderValue::from_static("Basic cHJpdmF0ZTpwcml2YXRl");
    let dataset: Vec<(Vec<HeaderValue>, StatusCode)> = vec![
        // Not visible ASCII characters.
        (
            vec![HeaderValue::from_bytes(b"Basic \xff").unwrap()],
            StatusCode::BAD_REQUEST,
        ),
        // Multiple headers.
        (vec![basic.clone(), basic.clone()], StatusCode::BAD_REQUEST),
        (
            vec![HeaderValue::from_static("Bearer token")],
            StatusCode::BAD_REQUEST,
        ),
        (
            vec![HeaderValue::from_static("Basic")],
            StatusCode::BAD_REQUEST,
        ),
        (
            vec![HeaderValue::from_static("Basic !!!!")],
            StatusCode::BAD_REQUEST,
        ),
        // `test` without the password.
        (
            vec![HeaderValue::from_static("Basic dGVzdA==")],
            StatusCode::BAD_REQUEST,
        ),
        // The user is not UTF-8 (`\xff:a`).
        (
            vec![HeaderValue::from_static("Basic /zph")],
            StatusCode::BAD_REQUEST,
        ),
        // `test:` without padding is decoded, but the client is invalid.
        (
            vec![HeaderValue::from_static("Basic dGVzdDo")],
            StatusCode::UNAUTHORIZED,
        ),
        // `nonexist:pass` with a nonexistent client.
        (
            vec![HeaderValue::from_static("Basic bm9uZXhpc3Q6cGFzcw==")],
            StatusCode::UNAUTHORIZED,
        ),
        // `bad-scope:bad-scope` with an invalid scope of the client.
        (
            vec![HeaderValue::from_static(
                "Basic YmFkLXNjb3BlOmJhZC1zY29wZQ==",
            )],
            StatusCode::UNAUTHORIZED,
        ),
        // `a\0:b` with a NUL character in the user.
        (
            vec![HeaderValue::from_static("Basic YQA6Yg==")],
            StatusCode::BAD_REQUEST,
        ),
    ];
    // The built-in redirect path.
    let resp = runtime.block_on(async { server.get("/auth/oauth2/redirect").await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;

    for (headers, expect_status) in dataset {
        let mut req = server.post("/auth/oauth2/token");
        for header in headers.iter() {
            req = req.add_header(header::AUTHORIZATION, header.clone());
        }
        let resp = runtime.block_on(async { req.form(&params).await });
        if resp.status_code() != expect_status {
            return Err(format!(
                "header {:?} response {} not {}",
                headers,
                resp.status_code(),
                expect_status
            ));
        }
    }

    // NUL characters in the query or the form body.
    let uris = [
        "/auth/oauth2/auth?state=a%00b",
        "/auth/oauth2/login?state=a%00b",
        "/auth/oauth2/authorize?state=a%00b",
    ];
    for uri in uris {
        let resp = runtime.block_on(async { server.get(uri).await });
        if resp.status_code() != StatusCode::BAD_REQUEST {
            return Err(format!("GET {} response {}", uri, resp.status_code()));
        }
    }
    let params = request::PostTokenClientRequest {
        grant_type: "client_credentials".to_string(),
        scope: Some("a\0b".to_string()),
    };
    let req = server
        .post("/auth/oauth2/token")
        .add_header(header::AUTHORIZATION, basic.clone());
    let resp = runtime.block_on(async { req.form(&params).await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;
    let req = server
        .post("/auth/oauth2/login")
        .content_type("application/x-www-form-urlencoded")
        .bytes(Bytes::from_static(b"account=a\0b&password=pass"));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;
    let req = server
        .post("/auth/oauth2/refresh")
        .add_header(header::AUTHORIZATION, basic.clone())
        .content_type("application/x-www-form-urlencoded")
        .bytes(Bytes::from_static(
            b"grant_type=refresh_token&refresh_token=a%00b",
        ));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;
    let req = server
        .post("/auth/oauth2/authorize")
        .content_type("application/x-www-form-urlencoded")
        .bytes(Bytes::from_static(b"state=a%00b"));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;

    // The body exceeds the default limit (2 MiB).
    let req = server
        .post("/auth/oauth2/login")
        .content_type("application/x-www-form-urlencoded")
        .bytes(Bytes::from(vec![b'a'; 3 * 1024 * 1024]));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)
}

/// Test the middleware with tokens of nonexistent users or clients, and invalid headers.
pub fn middleware_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let model = state.routes_state.as_ref().unwrap().model.clone();
    let runtime = state.runtime.as_ref().unwrap();

    let now = Timestamp::now();
    let tokens = [
        ("token_no_user", "no-user", "public"),
        ("token_no_client", "dev", "no-client"),
    ];
    for (token, user_id, client_id) in tokens {
        let access = AccessToken {
            access_token: token.to_string(),
            refresh_token: None,
            expires_at: now + SignedDuration::from_hours(1),
            scope: None,
            client_id: client_id.to_string(),
            redirect_uri: crate::TEST_REDIRECT_URI.to_string(),
            user_id: user_id.to_string(),
        };
        if let Err(e) = runtime.block_on(async { model.access_token().add(&access).await }) {
            return Err(format!("add access token {} error: {}", token, e));
        }
    }

    let app = Router::new()
        .route("/", routing::get(dummy_handler))
        .layer(AuthService::new(&model, HashMap::new()));
    let server = TestServer::new(app);
    let dataset = [
        (
            HeaderValue::from_static("Bearer token_no_user"),
            StatusCode::FORBIDDEN,
        ),
        (
            HeaderValue::from_static("Bearer token_no_client"),
            StatusCode::FORBIDDEN,
        ),
        (
            HeaderValue::from_bytes(b"Bearer \xff").unwrap(),
            StatusCode::BAD_REQUEST,
        ),
    ];
    for (header, expect_status) in dataset {
        let req = server
            .get("/")
            .add_header(header::AUTHORIZATION, header.clone());
        let resp = runtime.block_on(async { req.await });
        if resp.status_code() != expect_status {
            return Err(format!(
                "header {:?} status {} not {}",
                header,
                resp.status_code(),
                expect_status
            ));
        }
    }
    Ok(())
}
