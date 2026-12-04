use std::collections::HashMap;

use axum::{
    Router,
    http::{HeaderValue, StatusCode, header},
};
use axum_test::TestServer;
use jiff::Timestamp;
use laboratory::{SpecContext, expect};
use serde_json::json;

use sylvia_iot_auth::routes;
use sylvia_iot_corelib::role::Role;

use super::{super::libs::create_user, STATE, libs::get_token};
use crate::TestState;

/// Test `GET/PATCH /telemetry` permissions.
pub fn telemetry(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let mut roles = HashMap::<String, bool>::new();
    roles.insert(Role::ADMIN.to_string(), true);
    for (user_id, roles) in [("admin", roles), ("user", HashMap::new())] {
        let user = create_user(user_id, Timestamp::now(), roles);
        if let Err(e) = runtime.block_on(async { routes_state.model.user().add(&user).await }) {
            return Err(format!("add user {} error: {}", user_id, e));
        }
    }
    let admin = get_token(runtime, routes_state, "admin")?;
    let user = get_token(runtime, routes_state, "user")?;

    let app = Router::new().merge(routes::telemetry::new_service("/telemetry", routes_state));
    let server = TestServer::new(app);
    let auth = |token: &str| HeaderValue::from_str(format!("Bearer {}", token).as_str()).unwrap();

    let req = server
        .get("/telemetry")
        .add_header(header::AUTHORIZATION, auth(admin.as_str()));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;

    let req = server
        .get("/telemetry")
        .add_header(header::AUTHORIZATION, auth(user.as_str()));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::FORBIDDEN)?;

    // The telemetry is not initialized in tests.
    let req = server
        .patch("/telemetry")
        .add_header(header::AUTHORIZATION, auth(admin.as_str()))
        .json(&json!({"data": {"mqPropagation": false}}));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)
}
