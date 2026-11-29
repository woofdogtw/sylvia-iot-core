use jiff::SignedDuration;
use laboratory::expect;
use tokio::runtime::Runtime;

use sylvia_iot_broker::models::unit_invite::{QueryCond, UnitInvite, UnitInviteModel};
use sylvia_iot_corelib::timestamp;

/// Test `add()` and `get()`.
pub fn add_get(runtime: &Runtime, model: &dyn UnitInviteModel) -> Result<(), String> {
    let now = timestamp::now_ms();
    let invite = new_invite("invite_id_add", "unit_id_add", "hash_add", now, 2);
    if let Err(e) = runtime.block_on(async { model.add(&invite).await }) {
        return Err(format!("model.add() error: {}", e));
    }
    let dup = new_invite("invite_id_add", "unit_id_add", "hash_add2", now, 2);
    if runtime.block_on(async { model.add(&dup).await }).is_ok() {
        return Err("model.add() duplicate ID should fail".to_string());
    }
    let dup = new_invite("invite_id_add2", "unit_id_add", "hash_add", now, 2);
    if runtime.block_on(async { model.add(&dup).await }).is_ok() {
        return Err("model.add() duplicate code should fail".to_string());
    }

    let dataset = [
        QueryCond {
            invite_id: Some("invite_id_add"),
            ..Default::default()
        },
        QueryCond {
            code_hash: Some("hash_add"),
            ..Default::default()
        },
        QueryCond {
            invite_id: Some("invite_id_add"),
            unit_id: Some("unit_id_add"),
            ..Default::default()
        },
    ];
    for cond in dataset.iter() {
        match runtime.block_on(async { model.get(cond).await }) {
            Err(e) => return Err(format!("model.get() error: {}", e)),
            Ok(None) => return Err("model.get() should get one".to_string()),
            Ok(Some(get_invite)) => expect(get_invite).to_equal(new_invite(
                "invite_id_add",
                "unit_id_add",
                "hash_add",
                now,
                2,
            ))?,
        }
    }
    let cond = QueryCond {
        invite_id: Some("invite_id_add"),
        unit_id: Some("unit_id_other"),
        ..Default::default()
    };
    match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => Err(format!("model.get() none error: {}", e)),
        Ok(invite) => expect(invite).to_equal(None),
    }
}

/// Test `list()`.
pub fn list(runtime: &Runtime, model: &dyn UnitInviteModel) -> Result<(), String> {
    let now = timestamp::now_ms();
    let dataset = [
        new_invite(
            "invite_id_list2",
            "unit_id_list",
            "hash_list2",
            now + ms(1),
            1,
        ),
        new_invite("invite_id_list1", "unit_id_list", "hash_list1", now, 1),
        new_invite("invite_id_list3", "unit_id_other", "hash_list3", now, 1),
    ];
    for invite in dataset.iter() {
        if let Err(e) = runtime.block_on(async { model.add(invite).await }) {
            return Err(format!("model.add() error: {}", e));
        }
    }
    let list = match runtime.block_on(async { model.list("unit_id_list").await }) {
        Err(e) => return Err(format!("model.list() error: {}", e)),
        Ok(list) => list,
    };
    let ids: Vec<&str> = list.iter().map(|i| i.invite_id.as_str()).collect();
    expect(ids).to_equal(vec!["invite_id_list1", "invite_id_list2"])?;
    match runtime.block_on(async { model.list("unit_id_none").await }) {
        Err(e) => Err(format!("model.list() none error: {}", e)),
        Ok(list) => expect(list.len()).to_equal(0),
    }
}

/// Test `del()`.
pub fn del(runtime: &Runtime, model: &dyn UnitInviteModel) -> Result<(), String> {
    let now = timestamp::now_ms();
    let dataset = [
        new_invite("invite_id_del1", "unit_id_del1", "hash_del1", now, 1),
        new_invite("invite_id_del2", "unit_id_del1", "hash_del2", now, 1),
        new_invite("invite_id_del3", "unit_id_del2", "hash_del3", now, 1),
        new_invite(
            "invite_id_del4",
            "unit_id_del2",
            "hash_del4",
            now + ms(10),
            1,
        ),
    ];
    for invite in dataset.iter() {
        if let Err(e) = runtime.block_on(async { model.add(invite).await }) {
            return Err(format!("model.add() error: {}", e));
        }
    }
    let count = |unit_id: &str| -> Result<usize, String> {
        match runtime.block_on(async { model.list(unit_id).await }) {
            Err(e) => Err(format!("model.list() error: {}", e)),
            Ok(list) => Ok(list.len()),
        }
    };

    // By ID with another unit does nothing.
    let cond = QueryCond {
        invite_id: Some("invite_id_del1"),
        unit_id: Some("unit_id_del2"),
        ..Default::default()
    };
    if let Err(e) = runtime.block_on(async { model.del(&cond).await }) {
        return Err(format!("model.del() other unit error: {}", e));
    }
    expect(count("unit_id_del1")?).to_equal(2)?;
    let cond = QueryCond {
        invite_id: Some("invite_id_del1"),
        unit_id: Some("unit_id_del1"),
        ..Default::default()
    };
    if let Err(e) = runtime.block_on(async { model.del(&cond).await }) {
        return Err(format!("model.del() by ID error: {}", e));
    }
    expect(count("unit_id_del1")?).to_equal(1)?;

    // Expired ones (the expiration time is 1 day after creation).
    let cond = QueryCond {
        unit_id: Some("unit_id_del2"),
        expired_before: Some(now + SignedDuration::from_hours(24) + ms(5)),
        ..Default::default()
    };
    if let Err(e) = runtime.block_on(async { model.del(&cond).await }) {
        return Err(format!("model.del() expired error: {}", e));
    }
    let list = match runtime.block_on(async { model.list("unit_id_del2").await }) {
        Err(e) => return Err(format!("model.list() error: {}", e)),
        Ok(list) => list,
    };
    expect(list.len()).to_equal(1)?;
    expect(list[0].invite_id.as_str()).to_equal("invite_id_del4")?;

    // By unit.
    let cond = QueryCond {
        unit_id: Some("unit_id_del1"),
        ..Default::default()
    };
    if let Err(e) = runtime.block_on(async { model.del(&cond).await }) {
        return Err(format!("model.del() by unit error: {}", e));
    }
    expect(count("unit_id_del1")?).to_equal(0)?;
    expect(count("unit_id_del2")?).to_equal(1)
}

/// Test `use_once()`.
pub fn use_once(runtime: &Runtime, model: &dyn UnitInviteModel) -> Result<(), String> {
    let now = timestamp::now_ms();
    let invite = new_invite("invite_id_use", "unit_id_use", "hash_use", now, 2);
    if let Err(e) = runtime.block_on(async { model.add(&invite).await }) {
        return Err(format!("model.add() error: {}", e));
    }
    let expired_at = invite.expired_at;
    let dataset = [
        ("invite_id_use", expired_at, false),
        ("invite_id_use", now, true),
        ("invite_id_use", now, true),
        ("invite_id_use", now, false),
        ("invite_id_none", now, false),
    ];
    for (invite_id, time, expect_used) in dataset {
        match runtime.block_on(async { model.use_once(invite_id, time).await }) {
            Err(e) => return Err(format!("model.use_once() error: {}", e)),
            Ok(used) => {
                if used != expect_used {
                    return Err(format!("use {} at {}: {}", invite_id, time, used));
                }
            }
        }
    }
    let cond = QueryCond {
        invite_id: Some("invite_id_use"),
        ..Default::default()
    };
    match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => Err(format!("model.get() error: {}", e)),
        Ok(None) => Err("model.get() should get one".to_string()),
        Ok(Some(invite)) => {
            expect(invite.max_uses).to_equal(2)?;
            expect(invite.remaining_uses).to_equal(0)
        }
    }
}

fn ms(millis: i64) -> SignedDuration {
    SignedDuration::from_millis(millis)
}

/// Creates an invitation that expires 1 day after `created_at`.
fn new_invite(
    invite_id: &str,
    unit_id: &str,
    code_hash: &str,
    created_at: jiff::Timestamp,
    max_uses: u64,
) -> UnitInvite {
    UnitInvite {
        invite_id: invite_id.to_string(),
        unit_id: unit_id.to_string(),
        code_hash: code_hash.to_string(),
        created_at,
        expired_at: created_at + SignedDuration::from_hours(24),
        created_by: "creator".to_string(),
        max_uses,
        remaining_uses: max_uses,
    }
}
