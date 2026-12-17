use axum::http::{HeaderValue, Method, StatusCode, header};
use laboratory::{SpecContext, expect};
use serde_json::Value;

use super::{
    super::libs::{new_test_server, test_count, test_invalid_param, test_invalid_token, test_list},
    STATE, TOKEN_MANAGER,
};
use crate::TestState;

pub fn get(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(runtime, &routes_state, Method::GET, "/coremgr/api/v1/user")
}

pub fn patch(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(
        runtime,
        &routes_state,
        Method::PATCH,
        "/coremgr/api/v1/user",
    )
}

pub fn get_identity(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    for uri in [
        "/coremgr/api/v1/user/identity",
        "/coremgr/api/v1/user/manager/identity",
    ] {
        test_invalid_token(runtime, &routes_state, Method::GET, uri)?;

        let server = new_test_server(routes_state)?;
        let req = server.get(uri).add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        );
        let resp = runtime.block_on(async { req.await });
        expect(resp.status_code()).to_equal(StatusCode::OK)?;
        let body: Value = resp.json();
        expect(body["data"].as_array().map(|a| a.len())).to_equal(Some(0))?;
    }
    Ok(())
}

pub fn post_admin(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(runtime, &routes_state, Method::POST, "/coremgr/api/v1/user")
}

pub fn get_admin_count(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(
        runtime,
        &routes_state,
        Method::GET,
        "/coremgr/api/v1/user/count",
    )?;

    let server = new_test_server(routes_state)?;
    let req = server.get("/coremgr/api/v1/user/count");
    test_invalid_param(runtime, req, "err_param")?;

    test_count(
        runtime,
        &routes_state,
        "/coremgr/api/v1/user/count",
        &[("contains", "10")],
        TOKEN_MANAGER,
        11,
    )
}

pub fn get_admin_list(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_list(
        runtime,
        routes_state,
        "/coremgr/api/v1/user/list",
        TOKEN_MANAGER,
        "account,createdAt,modifiedAt,verifiedAt,roles,name,info",
    )?;

    let server = new_test_server(routes_state)?;
    let req = server.get("/coremgr/api/v1/user/list");
    test_invalid_param(runtime, req, "err_param")?;

    test_count(
        runtime,
        &routes_state,
        "/coremgr/api/v1/user/list",
        &[("contains", "10")],
        TOKEN_MANAGER,
        11,
    )
}

pub fn get_admin(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(
        runtime,
        &routes_state,
        Method::GET,
        "/coremgr/api/v1/user/id",
    )
}

pub fn patch_admin(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(
        runtime,
        &routes_state,
        Method::PATCH,
        "/coremgr/api/v1/user/id",
    )
}

pub fn delete_admin(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(
        runtime,
        &routes_state,
        Method::DELETE,
        "/coremgr/api/v1/user/id",
    )
}
