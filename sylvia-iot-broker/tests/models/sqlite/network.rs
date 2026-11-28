use std::collections::HashMap;

use laboratory::{SpecContext, expect};
use serde_json::{Map, Value};
use sqlx::{AssertSqlSafe, QueryBuilder, Sqlite};

use sylvia_iot_broker::models::{Model, network::QueryCond};

use super::{super::common::network as common_test, STATE, TestState};
use sylvia_iot_corelib::timestamp;

const TABLE_NAME: &'static str = "network";
const FIELDS: &'static [&'static str] = &[
    "network_id",
    "code",
    "unit_id",
    "unit_code",
    "created_at",
    "modified_at",
    "host_uri",
    "name",
    "info",
];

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
    let model = state.sqlite.as_ref().unwrap().network();

    let result = runtime.block_on(async { model.init().await });
    expect(result.is_ok()).to_equal(true)
}

/// Test `get()` by specifying a network ID.
pub fn get_by_network_id(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let conn = state.sqlite.as_ref().unwrap().get_connection();
    let model = state.sqlite.as_ref().unwrap().network();

    let now = timestamp::now_ms();
    let mut builder = QueryBuilder::<Sqlite>::new(format!(
        "INSERT INTO {} ({}) VALUES (",
        TABLE_NAME,
        FIELDS.join(",")
    ));
    builder
        .separated(",")
        .push_bind("network_id_get_none")
        .push_bind("code_get_none")
        .push_bind("")
        .push_bind("")
        .push_bind(now.as_millisecond())
        .push_bind(now.as_millisecond())
        .push_bind("host_uri_get")
        .push_bind("")
        .push_bind("{}")
        .push_unseparated(")");
    if let Err(e) = runtime.block_on(async { builder.build().execute(conn).await }) {
        return Err(format!("insert_into() none error: {}", e.to_string()));
    }

    let cond = QueryCond {
        network_id: Some("network_id_not_exist"),
        ..Default::default()
    };
    match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => return Err(format!("model.get() error: {}", e)),
        Ok(network) => match network {
            None => (),
            Some(_) => return Err(format!("should not get not-exist one")),
        },
    };

    let cond = QueryCond {
        network_id: Some("network_id_get_none"),
        ..Default::default()
    };
    let network = match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => return Err(format!("model.get() none error: {}", e)),
        Ok(network) => match network {
            None => return Err("should get none one".to_string()),
            Some(network) => network,
        },
    };
    expect(network.network_id).to_equal("network_id_get_none".to_string())?;
    expect(network.code).to_equal("code_get_none".to_string())?;
    expect(network.unit_id).to_equal(None)?;
    expect(network.unit_code).to_equal(None)?;
    expect(network.created_at).to_equal(now)?;
    expect(network.modified_at).to_equal(now)?;
    expect(network.host_uri).to_equal("host_uri_get".to_string())?;
    expect(network.name).to_equal("".to_string())?;
    expect(network.info).to_equal(Map::<String, Value>::new())?;

    let mut builder = QueryBuilder::<Sqlite>::new(format!(
        "INSERT INTO {} ({}) VALUES (",
        TABLE_NAME,
        FIELDS.join(",")
    ));
    builder
        .separated(",")
        .push_bind("network_id_get_some")
        .push_bind("code_get_some")
        .push_bind("unit_id_get")
        .push_bind("unit_code_get")
        .push_bind(now.as_millisecond())
        .push_bind(now.as_millisecond())
        .push_bind("host_uri_get")
        .push_bind("name_get")
        .push_bind("{\"boolean\":false,\"string\":\"string\",\"number\":1,\"object\":{\"array\":[\"array\"]}}")
        .push_unseparated(")");
    if let Err(e) = runtime.block_on(async { builder.build().execute(conn).await }) {
        return Err(format!("insert_into() some error: {}", e.to_string()));
    }

    let cond = QueryCond {
        network_id: Some("network_id_get_some"),
        ..Default::default()
    };
    let network = match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => return Err(format!("model.get() some error: {}", e)),
        Ok(network) => match network {
            None => return Err("should get some one".to_string()),
            Some(network) => network,
        },
    };
    expect(network.network_id).to_equal("network_id_get_some".to_string())?;
    expect(network.code).to_equal("code_get_some".to_string())?;
    expect(network.unit_id).to_equal(Some("unit_id_get".to_string()))?;
    expect(network.unit_code).to_equal(Some("unit_code_get".to_string()))?;
    expect(network.created_at).to_equal(now)?;
    expect(network.modified_at).to_equal(now)?;
    expect(network.host_uri).to_equal("host_uri_get".to_string())?;
    expect(network.name).to_equal("name_get".to_string())?;

    match network.info.get("boolean") {
        Some(Value::Bool(v)) => match *v {
            false => (),
            true => return Err("wrong info.boolean value".to_string()),
        },
        _ => return Err("wrong info.boolean type".to_string()),
    }
    match network.info.get("string") {
        Some(Value::String(v)) => match v.as_str() {
            "string" => (),
            _ => return Err("wrong info.string value".to_string()),
        },
        _ => return Err("wrong info.string type".to_string()),
    }
    match network.info.get("number") {
        Some(Value::Number(v)) => match v.as_i64() {
            Some(1) => (),
            _ => return Err("wrong info.number value".to_string()),
        },
        _ => return Err("wrong info.number type".to_string()),
    }
    match network.info.get("object") {
        Some(Value::Object(v)) => {
            if v.len() != 1 {
                return Err("wrong info.object key length not 1".to_string());
            }
            match v.get("array") {
                Some(Value::Array(v)) => {
                    if v.len() != 1 {
                        return Err("wrong info.object.array length not 1".to_string());
                    }
                    match v.get(0) {
                        Some(Value::String(v)) => match v.as_str() {
                            "array" => (),
                            _ => return Err("wrong info.object.array content value".to_string()),
                        },
                        _ => return Err("wrong info.object.array content type".to_string()),
                    }
                }
                _ => return Err("wrong info.object.array type".to_string()),
            }
        }
        _ => return Err("wrong info.object type".to_string()),
    }
    Ok(())
}

/// Test `get()` by specifying a network code.
pub fn get_by_code(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let conn = state.sqlite.as_ref().unwrap().get_connection();
    let model = state.sqlite.as_ref().unwrap().network();

    let now = timestamp::now_ms();
    let mut builder = QueryBuilder::<Sqlite>::new(format!(
        "INSERT INTO {} ({}) VALUES (",
        TABLE_NAME,
        FIELDS.join(",")
    ));
    builder
        .separated(",")
        .push_bind("network_id_get")
        .push_bind("code_get")
        .push_bind("")
        .push_bind("")
        .push_bind(now.as_millisecond())
        .push_bind(now.as_millisecond())
        .push_bind("host_uri_get")
        .push_bind("name_get")
        .push_bind("{}")
        .push_unseparated(")");
    if let Err(e) = runtime.block_on(async { builder.build().execute(conn).await }) {
        return Err(format!("insert_into() error: {}", e.to_string()));
    }

    let cond = QueryCond {
        code: Some("code_not_exist"),
        ..Default::default()
    };
    match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => return Err(format!("model.get() error: {}", e)),
        Ok(network) => match network {
            None => (),
            Some(_) => return Err(format!("should not get not-exist one")),
        },
    };

    let cond = QueryCond {
        code: Some("code_get"),
        ..Default::default()
    };
    let network = match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => return Err(format!("model.get() error: {}", e)),
        Ok(network) => match network {
            None => return Err("should get one".to_string()),
            Some(network) => network,
        },
    };
    expect(network.network_id).to_equal("network_id_get".to_string())?;
    expect(network.code).to_equal("code_get".to_string())?;
    expect(network.unit_id).to_equal(None)?;
    expect(network.unit_code).to_equal(None)?;
    expect(network.created_at).to_equal(now)?;
    expect(network.modified_at).to_equal(now)?;
    expect(network.host_uri).to_equal("host_uri_get".to_string())?;
    expect(network.name).to_equal("name_get".to_string())?;
    expect(network.info).to_equal(Map::<String, Value>::new())
}

/// Test `get()` by specifying a pair of unit ID and network ID.
pub fn get_by_unit_network(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let conn = state.sqlite.as_ref().unwrap().get_connection();
    let model = state.sqlite.as_ref().unwrap().network();

    let now = timestamp::now_ms();
    let network_id_get_none = "network_id_get_none";
    let network_id_get_some = "network_id_get_some";
    let network_id_not_get = "network_id_not_get";
    let network_id_get_other = "network_id_get_other";
    let mut builder = QueryBuilder::<Sqlite>::new(format!(
        "INSERT INTO {} ({}) VALUES (",
        TABLE_NAME,
        FIELDS.join(",")
    ));
    builder
        .separated(",")
        .push_bind(network_id_get_none)
        .push_bind("code_get")
        .push_bind("")
        .push_bind("")
        .push_bind(now.as_millisecond())
        .push_bind(now.as_millisecond())
        .push_bind("host_uri_get")
        .push_bind("name_get")
        .push_bind("{}")
        .push_unseparated(")");
    if let Err(e) = runtime.block_on(async { builder.build().execute(conn).await }) {
        return Err(format!("insert_into() none error: {}", e.to_string()));
    }
    let mut builder = QueryBuilder::<Sqlite>::new(format!(
        "INSERT INTO {} ({}) VALUES (",
        TABLE_NAME,
        FIELDS.join(",")
    ));
    builder
        .separated(",")
        .push_bind(network_id_get_some)
        .push_bind("code_get")
        .push_bind("unit_id_get")
        .push_bind("unit_code_get")
        .push_bind(now.as_millisecond())
        .push_bind(now.as_millisecond())
        .push_bind("host_uri_get")
        .push_bind("name_get")
        .push_bind("{}")
        .push_unseparated(")");
    if let Err(e) = runtime.block_on(async { builder.build().execute(conn).await }) {
        return Err(format!("insert_into() some error: {}", e.to_string()));
    }
    let mut builder = QueryBuilder::<Sqlite>::new(format!(
        "INSERT INTO {} ({}) VALUES (",
        TABLE_NAME,
        FIELDS.join(",")
    ));
    builder
        .separated(",")
        .push_bind(network_id_not_get)
        .push_bind("code_not_get")
        .push_bind("unit_id_get")
        .push_bind("unit_code_get")
        .push_bind(now.as_millisecond())
        .push_bind(now.as_millisecond())
        .push_bind("host_uri_get")
        .push_bind("name_get")
        .push_bind("{}")
        .push_unseparated(")");
    if let Err(e) = runtime.block_on(async { builder.build().execute(conn).await }) {
        return Err(format!("insert_into() not-get error: {}", e.to_string()));
    }
    let mut builder = QueryBuilder::<Sqlite>::new(format!(
        "INSERT INTO {} ({}) VALUES (",
        TABLE_NAME,
        FIELDS.join(",")
    ));
    builder
        .separated(",")
        .push_bind(network_id_get_other)
        .push_bind("code_get")
        .push_bind("unit_id_get_other")
        .push_bind("unit_code_get_other")
        .push_bind(now.as_millisecond())
        .push_bind(now.as_millisecond())
        .push_bind("host_uri_get")
        .push_bind("name_get")
        .push_bind("{}")
        .push_unseparated(")");
    if let Err(e) = runtime.block_on(async { builder.build().execute(conn).await }) {
        return Err(format!("insert_into() get other error: {}", e.to_string()));
    }

    let cond = QueryCond {
        network_id: Some(network_id_get_none),
        unit_id: Some(None),
        ..Default::default()
    };
    let network = match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => return Err(format!("model.get() none error: {}", e)),
        Ok(network) => match network {
            None => return Err("should get none one".to_string()),
            Some(network) => network,
        },
    };
    if network.network_id.as_str() != network_id_get_none {
        return Err("get wrong network".to_string());
    }

    let cond = QueryCond {
        network_id: Some(network_id_get_some),
        unit_id: Some(Some("unit_id_get")),
        ..Default::default()
    };
    let network = match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => return Err(format!("model.get() some error: {}", e)),
        Ok(network) => match network {
            None => return Err("should get some one".to_string()),
            Some(network) => network,
        },
    };
    if network.network_id.as_str() != network_id_get_some {
        return Err("get wrong network".to_string());
    }

    let cond = QueryCond {
        network_id: Some(network_id_get_other),
        unit_id: Some(Some("unit_id_get")),
        ..Default::default()
    };
    match runtime.block_on(async { model.get(&cond).await }) {
        Err(e) => return Err(format!("model.get() other error: {}", e)),
        Ok(network) => match network {
            None => (),
            Some(_) => return Err("should not get other one".to_string()),
        },
    }
    Ok(())
}

/// Test `add()`.
pub fn add(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::add(runtime, model)
}

/// Test `add()` with duplicate key.
pub fn add_dup(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::add_dup(runtime, model)
}

/// Test `add()`, `get()`, `list()`, `update()` and `del()` with special characters.
pub fn add_special(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::add_special(runtime, model)
}

/// Test `del()` by specifying a network ID.
pub fn del_by_network_id(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::del_by_network_id(runtime, model)
}

/// Test `del()` twice.
pub fn del_twice(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::del_twice(runtime, model)
}

/// Test `del()` by specifying a unit ID.
pub fn del_by_unit_id(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::del_by_unit_id(runtime, model)
}

/// Test `del()` by specifying a pair of unit ID and network ID.
pub fn del_by_unit_network(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::del_by_unit_network(runtime, model)
}

/// Test `update()`.
pub fn update(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::update(runtime, model)
}

/// Test `update()` with a non-exist condition.
pub fn update_not_exist(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::update_not_exist(runtime, model)
}

/// Test `update()` with invalid update content.
pub fn update_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::update_invalid(runtime, model)
}

/// Test `count()`.
pub fn count(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::count(runtime, model)?;
    common_test::count_nul(runtime, model)
}

/// Test `list()`.
pub fn list(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::list(runtime, model)
}

/// Test `list()` with sorting.
pub fn list_sort(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::list_sort(runtime, model)
}

/// Test `list()` with offset/limit.
pub fn list_offset_limit(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::list_offset_limit(runtime, model)
}

/// Test `list()` with cursors.
pub fn list_cursor(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let model = state.sqlite.as_ref().unwrap().network();

    common_test::list_cursor(runtime, model)
}
