use jiff::SignedDuration;
use laboratory::expect;
use tokio::runtime::Runtime;

use sylvia_iot_auth::models::oidc_state::{OidcState, OidcStateModel};
use sylvia_iot_corelib::timestamp;

/// Test `get()` and `add()`.
pub fn add_get(runtime: &Runtime, model: &dyn OidcStateModel) -> Result<(), String> {
    let item = new_item("state_id_add");
    if let Err(e) = runtime.block_on(async { model.add(&item).await }) {
        return Err(format!("model.add() error: {}", e));
    }
    match runtime.block_on(async { model.get("state_id_not_exist").await }) {
        Err(e) => return Err(format!("model.get() not-exist error: {}", e)),
        Ok(get_item) => expect(get_item.is_none()).to_equal(true)?,
    }
    match runtime.block_on(async { model.get(item.state_id.as_str()).await }) {
        Err(e) => Err(format!("model.get() error: {}", e)),
        Ok(get_item) => expect(get_item).to_equal(Some(item)),
    }
}

/// Test `add()` with duplicate key.
pub fn add_dup(runtime: &Runtime, model: &dyn OidcStateModel) -> Result<(), String> {
    let item = new_item("state_id_dup");
    if let Err(e) = runtime.block_on(async { model.add(&item).await }) {
        return Err(format!("model.add() error: {}", e));
    }
    if let Ok(_) = runtime.block_on(async { model.add(&item).await }) {
        return Err("model.add() duplicate should error".to_string());
    }
    Ok(())
}

/// Test `del()`.
pub fn del(runtime: &Runtime, model: &dyn OidcStateModel) -> Result<(), String> {
    let item_del = new_item("state_id_del");
    let item_not_del = new_item("state_id_not_del");
    if let Err(e) = runtime.block_on(async {
        model.add(&item_del).await?;
        model.add(&item_not_del).await?;
        model.del(item_del.state_id.as_str()).await?;
        model.del(item_del.state_id.as_str()).await
    }) {
        return Err(format!("model.add()/del() error: {}", e));
    }
    match runtime.block_on(async { model.get(item_del.state_id.as_str()).await }) {
        Err(e) => return Err(format!("model.get() deleted error: {}", e)),
        Ok(get_item) => expect(get_item.is_none()).to_equal(true)?,
    }
    match runtime.block_on(async { model.get(item_not_del.state_id.as_str()).await }) {
        Err(e) => Err(format!("model.get() not-deleted error: {}", e)),
        Ok(get_item) => expect(get_item.is_some()).to_equal(true),
    }
}

/// Creates an item that expires in one hour.
pub fn new_item(state_id: &str) -> OidcState {
    OidcState {
        state_id: state_id.to_string(),
        expires_at: timestamp::now_ms() + SignedDuration::from_hours(1),
        provider: "google".to_string(),
        nonce: "nonce".to_string(),
        code_verifier: "code_verifier".to_string(),
        login_state: "response_type=code&client_id=client".to_string(),
    }
}
