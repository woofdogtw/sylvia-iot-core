use laboratory::expect;
use tokio::runtime::Runtime;

use sylvia_iot_auth::models::user_identity::{QueryCond, UserIdentity, UserIdentityModel};
use sylvia_iot_corelib::timestamp;

/// Test `get()` and `add()`.
pub fn add_get(runtime: &Runtime, model: &dyn UserIdentityModel) -> Result<(), String> {
    let item = new_item("google", "subject_add", "user_id_add");
    if let Err(e) = runtime.block_on(async { model.add(&item).await }) {
        return Err(format!("model.add() error: {}", e));
    }
    match runtime.block_on(async { model.get("google", "subject_not_exist").await }) {
        Err(e) => return Err(format!("model.get() not-exist error: {}", e)),
        Ok(get_item) => expect(get_item.is_none()).to_equal(true)?,
    }
    match runtime.block_on(async { model.get("other", "subject_add").await }) {
        Err(e) => return Err(format!("model.get() other provider error: {}", e)),
        Ok(get_item) => expect(get_item.is_none()).to_equal(true)?,
    }
    match runtime.block_on(async { model.get("google", "subject_add").await }) {
        Err(e) => Err(format!("model.get() error: {}", e)),
        Ok(get_item) => expect(get_item).to_equal(Some(item)),
    }
}

/// Test `add()` with duplicate subjects or duplicate providers of a user.
pub fn add_dup(runtime: &Runtime, model: &dyn UserIdentityModel) -> Result<(), String> {
    let item = new_item("google", "subject_dup", "user_id_dup");
    if let Err(e) = runtime.block_on(async { model.add(&item).await }) {
        return Err(format!("model.add() error: {}", e));
    }
    let item = new_item("google", "subject_dup", "user_id_dup2");
    if let Ok(_) = runtime.block_on(async { model.add(&item).await }) {
        return Err("model.add() duplicate subject should error".to_string());
    }
    let item = new_item("google", "subject_dup2", "user_id_dup");
    if let Ok(_) = runtime.block_on(async { model.add(&item).await }) {
        return Err("model.add() duplicate provider of a user should error".to_string());
    }
    let item = new_item("other", "subject_dup", "user_id_dup");
    if let Err(e) = runtime.block_on(async { model.add(&item).await }) {
        return Err(format!("model.add() other provider error: {}", e));
    }
    Ok(())
}

/// Test `list()`.
pub fn list(runtime: &Runtime, model: &dyn UserIdentityModel) -> Result<(), String> {
    let items = vec![
        new_item("provider-b", "subject1", "user_id_list1"),
        new_item("provider-a", "subject1", "user_id_list1"),
        new_item("provider-a", "subject2", "user_id_list2"),
    ];
    for item in items.iter() {
        if let Err(e) = runtime.block_on(async { model.add(item).await }) {
            return Err(format!("model.add() error: {}", e));
        }
    }

    let cond = QueryCond {
        user_id: Some("user_id_list1"),
        ..Default::default()
    };
    let list = match runtime.block_on(async { model.list(&cond).await }) {
        Err(e) => return Err(format!("model.list() user error: {}", e)),
        Ok(list) => list,
    };
    expect(list.len()).to_equal(2)?;
    expect(list[0].provider.as_str()).to_equal("provider-a")?;
    expect(list[1].provider.as_str()).to_equal("provider-b")?;

    let cond = QueryCond {
        provider: Some("provider-a"),
        ..Default::default()
    };
    let list = match runtime.block_on(async { model.list(&cond).await }) {
        Err(e) => return Err(format!("model.list() provider error: {}", e)),
        Ok(list) => list,
    };
    expect(list.len()).to_equal(2)?;

    let cond = QueryCond {
        provider: Some("provider-a"),
        subject: Some("subject2"),
        ..Default::default()
    };
    let list = match runtime.block_on(async { model.list(&cond).await }) {
        Err(e) => return Err(format!("model.list() subject error: {}", e)),
        Ok(list) => list,
    };
    expect(list.len()).to_equal(1)?;
    expect(list[0].user_id.as_str()).to_equal("user_id_list2")?;

    let cond = QueryCond {
        user_id: Some("user_id_not_exist"),
        ..Default::default()
    };
    match runtime.block_on(async { model.list(&cond).await }) {
        Err(e) => Err(format!("model.list() not-exist error: {}", e)),
        Ok(list) => expect(list.len()).to_equal(0),
    }
}

/// Test `del()`.
pub fn del(runtime: &Runtime, model: &dyn UserIdentityModel) -> Result<(), String> {
    let items = vec![
        new_item("provider-a", "subject1", "user_id_del1"),
        new_item("provider-b", "subject1", "user_id_del1"),
        new_item("provider-a", "subject2", "user_id_del2"),
    ];
    for item in items.iter() {
        if let Err(e) = runtime.block_on(async { model.add(item).await }) {
            return Err(format!("model.add() error: {}", e));
        }
    }

    let cond = QueryCond {
        provider: Some("provider-a"),
        subject: Some("subject2"),
        ..Default::default()
    };
    if let Err(e) = runtime.block_on(async {
        model.del(&cond).await?;
        model.del(&cond).await
    }) {
        return Err(format!("model.del() subject error: {}", e));
    }
    match runtime.block_on(async { model.get("provider-a", "subject2").await }) {
        Err(e) => return Err(format!("model.get() subject error: {}", e)),
        Ok(get_item) => expect(get_item.is_none()).to_equal(true)?,
    }

    let cond = QueryCond {
        user_id: Some("user_id_del1"),
        ..Default::default()
    };
    if let Err(e) = runtime.block_on(async { model.del(&cond).await }) {
        return Err(format!("model.del() user error: {}", e));
    }
    match runtime.block_on(async { model.list(&cond).await }) {
        Err(e) => Err(format!("model.list() user error: {}", e)),
        Ok(list) => expect(list.len()).to_equal(0),
    }
}

/// Creates an item.
pub fn new_item(provider: &str, subject: &str, user_id: &str) -> UserIdentity {
    UserIdentity {
        provider: provider.to_string(),
        subject: subject.to_string(),
        user_id: user_id.to_string(),
        email: format!("{}@example.com", user_id),
        created_at: timestamp::now_ms(),
    }
}
