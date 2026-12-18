use std::collections::HashMap;

use jiff::SignedDuration;
use laboratory::{SpecContext, expect};
use sqlx::AssertSqlSafe;

use sylvia_iot_auth::models::Model;
use sylvia_iot_corelib::timestamp;

use super::{super::common::oidc_state as common_test, STATE, TestState};

const TABLE_NAME: &'static str = "oidc_state";

pub fn after_each_fn(state: &mut HashMap<&'static str, TestState>) -> () {
    let state = state.get_mut(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let conn = state.sqlite.as_ref().unwrap().get_connection();
    let sql = format!("DELETE FROM {}", TABLE_NAME);
    let _ = runtime.block_on(async { sqlx::query(AssertSqlSafe(sql)).execute(conn).await });
}

/// Test table initialization.
pub fn init(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().oidc_state();

    let result = runtime.block_on(async { model.init().await });
    expect(result.is_ok()).to_equal(true)
}

/// Test `add()` and `get()`.
pub fn add_get(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().oidc_state();

    common_test::add_get(runtime, model)
}

/// Test `add()` with duplicate key.
pub fn add_dup(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().oidc_state();

    common_test::add_dup(runtime, model)
}

/// Test `del()`.
pub fn del(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().oidc_state();

    common_test::del(runtime, model)
}

/// Test `add()` that removes expired states.
pub fn add_remove_expired(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().oidc_state();

    let mut item = common_test::new_item("state_id_expired");
    item.expires_at = timestamp::now_ms() - SignedDuration::from_hours(1);
    if let Err(e) = runtime.block_on(async {
        model.add(&item).await?;
        model.add(&common_test::new_item("state_id_valid")).await
    }) {
        return Err(format!("model.add() error: {}", e));
    }
    match runtime.block_on(async { model.get("state_id_expired").await }) {
        Err(e) => return Err(format!("model.get() expired error: {}", e)),
        Ok(get_item) => expect(get_item.is_none()).to_equal(true)?,
    }
    match runtime.block_on(async { model.get("state_id_valid").await }) {
        Err(e) => Err(format!("model.get() valid error: {}", e)),
        Ok(get_item) => expect(get_item.is_some()).to_equal(true),
    }
}
