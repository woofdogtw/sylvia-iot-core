use laboratory::expect;
use tokio::runtime::Runtime;

use sylvia_iot_broker::models::member::{Member, MemberModel};
use sylvia_iot_corelib::timestamp;

/// Test `upsert()` and `get()`.
pub fn upsert_get(runtime: &Runtime, model: &dyn MemberModel) -> Result<(), String> {
    let member = new_member("user_id_upsert", "account");
    if let Err(e) = runtime.block_on(async { model.upsert(&member).await }) {
        return Err(format!("model.upsert() error: {}", e));
    }
    match runtime.block_on(async { model.get("user_id_upsert").await }) {
        Err(e) => return Err(format!("model.get() error: {}", e)),
        Ok(get_member) => expect(get_member).to_equal(Some(member))?,
    }

    let member = new_member("user_id_upsert", "account_changed");
    if let Err(e) = runtime.block_on(async { model.upsert(&member).await }) {
        return Err(format!("model.upsert() replace error: {}", e));
    }
    match runtime.block_on(async { model.get("user_id_upsert").await }) {
        Err(e) => return Err(format!("model.get() replace error: {}", e)),
        Ok(get_member) => expect(get_member).to_equal(Some(member))?,
    }

    match runtime.block_on(async { model.get("user_id_none").await }) {
        Err(e) => Err(format!("model.get() none error: {}", e)),
        Ok(get_member) => expect(get_member).to_equal(None),
    }
}

/// Test `list()`.
pub fn list(runtime: &Runtime, model: &dyn MemberModel) -> Result<(), String> {
    let dataset = [
        new_member("user_id_list1", "account1"),
        new_member("user_id_list2", "account2"),
        new_member("user_id_list3", "account3"),
    ];
    for member in dataset.iter() {
        if let Err(e) = runtime.block_on(async { model.upsert(member).await }) {
            return Err(format!("model.upsert() error: {}", e));
        }
    }

    let user_ids = vec![
        "user_id_list3".to_string(),
        "user_id_none".to_string(),
        "user_id_list1".to_string(),
    ];
    let mut list = match runtime.block_on(async { model.list(&user_ids).await }) {
        Err(e) => return Err(format!("model.list() error: {}", e)),
        Ok(list) => list,
    };
    list.sort_by(|a, b| a.user_id.cmp(&b.user_id));
    expect(list).to_equal(vec![
        new_member("user_id_list1", "account1"),
        new_member("user_id_list3", "account3"),
    ])?;

    match runtime.block_on(async { model.list(&[]).await }) {
        Err(e) => Err(format!("model.list() empty error: {}", e)),
        Ok(list) => expect(list.len()).to_equal(0),
    }
}

/// Test `del()`.
pub fn del(runtime: &Runtime, model: &dyn MemberModel) -> Result<(), String> {
    for user_id in ["user_id_del1", "user_id_del2"] {
        let member = new_member(user_id, "account");
        if let Err(e) = runtime.block_on(async { model.upsert(&member).await }) {
            return Err(format!("model.upsert() error: {}", e));
        }
    }

    for _ in 0..2 {
        if let Err(e) = runtime.block_on(async { model.del("user_id_del1").await }) {
            return Err(format!("model.del() error: {}", e));
        }
    }
    match runtime.block_on(async { model.get("user_id_del1").await }) {
        Err(e) => return Err(format!("model.get() deleted error: {}", e)),
        Ok(get_member) => expect(get_member).to_equal(None)?,
    }
    match runtime.block_on(async { model.get("user_id_del2").await }) {
        Err(e) => Err(format!("model.get() other error: {}", e)),
        Ok(get_member) => expect(get_member.is_some()).to_equal(true),
    }
}

/// Creates a member with the same account and name.
fn new_member(user_id: &str, account: &str) -> Member {
    Member {
        user_id: user_id.to_string(),
        account: account.to_string(),
        name: account.to_string(),
        modified_at: timestamp::from_millis(1_700_000_000_000),
    }
}
