use std::collections::HashMap;

use axum::http::{HeaderValue, Method, StatusCode, header};
use jiff::Timestamp;
use laboratory::{SpecContext, expect};
use serde_json::{Value, json};

use sylvia_iot_auth::models::Model as AuthModel;
use sylvia_iot_broker::models::{Model, unit::QueryCond as UnitQueryCond};
use sylvia_iot_coremgr::libs::mq::{self, QueueType};

use super::{
    super::libs::{
        TOKEN_MEMBER, TOKEN_OWNER, create_application, create_network, create_unit, create_user,
        test_invalid_param, test_invalid_token, test_list,
    },
    STATE, TOKEN_MANAGER, application,
};
use crate::{TestState, routes::libs::new_test_server};

const DELETE_UNIT_ID: &'static str = "unit_delete";
const NOT_OWNER_UNIT_ID: &'static str = "unit_not_owner";

pub fn create_delete_rsc(state: &mut HashMap<&'static str, TestState>) -> () {
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();

    let user_id = "manager";
    let unit_id = DELETE_UNIT_ID;

    let item = create_unit(unit_id, user_id);
    if let Err(e) = runtime.block_on(async { broker_db.unit().add(&item).await }) {
        panic!("create delete unit error: {}", e);
    }

    for i in 100..150 {
        let name = format!("delete{}", i);
        let name = name.as_str();
        let item = create_application(name, format!("amqp://localhost/{}", name).as_str(), unit_id);
        if let Err(e) = runtime.block_on(async { broker_db.application().add(&item).await }) {
            panic!("create delete application error: {}", e);
        }
        let item = create_network(name, format!("amqp://localhost/{}", name).as_str(), unit_id);
        if let Err(e) = runtime.block_on(async { broker_db.network().add(&item).await }) {
            panic!("create delete network error: {}", e);
        }
    }
    for i in 150..201 {
        let name = format!("delete{}", i);
        let name = name.as_str();
        let item = create_application(name, "mqtt://localhost", unit_id);
        if let Err(e) = runtime.block_on(async { broker_db.application().add(&item).await }) {
            panic!("create delete application error: {}", e);
        }
        let item = create_network(name, "mqtt://localhost", unit_id);
        if let Err(e) = runtime.block_on(async { broker_db.network().add(&item).await }) {
            panic!("create delete network error: {}", e);
        }
    }
}

pub fn post(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(runtime, &routes_state, Method::POST, "/coremgr/api/v1/unit")
}

pub fn get_count(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(
        runtime,
        &routes_state,
        Method::GET,
        "/coremgr/api/v1/unit/count",
    )
}

pub fn get_list(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_list(
        runtime,
        routes_state,
        "/coremgr/api/v1/unit/list",
        TOKEN_MANAGER,
        "unitId,code,createdAt,modifiedAt,ownerId,memberIds,name,info",
    )
}

pub fn get(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    test_invalid_token(
        runtime,
        &routes_state,
        Method::GET,
        "/coremgr/api/v1/unit/id",
    )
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
        "/coremgr/api/v1/unit/id",
    )
}

pub fn delete(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let server = new_test_server(routes_state)?;

    let req = server
        .delete(format!("/coremgr/api/v1/unit/{}", DELETE_UNIT_ID).as_str())
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        );
    let resp = runtime.block_on(async { req.await });
    let status = resp.status_code();
    if status != StatusCode::NO_CONTENT {
        return Err(format!(
            "API not 204, status: {}, body: {}",
            status,
            resp.text()
        ));
    }
    Ok(())
}

pub fn delete_invalid(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let server = new_test_server(routes_state)?;
    let req = server.delete("/coremgr/api/v1/unit/test");
    test_invalid_param(runtime, req, "err_param")
}

/// Non-owners cannot clear message broker resources with the DELETE API.
pub fn delete_not_owner(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host_uri = format!("amqp://{}", crate::TEST_MQ_HOST);
    let unit_id = NOT_OWNER_UNIT_ID;
    let app_code = "not_owner";

    let mut unit = create_unit(unit_id, "owner");
    unit.member_ids.push("member".to_string());
    if let Err(e) = runtime.block_on(async { broker_db.unit().add(&unit).await }) {
        return Err(format!("add unit model info error: {}", e));
    }
    let server = new_test_server(routes_state)?;
    let req = server
        .post("/coremgr/api/v1/application")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_OWNER).as_str()).unwrap(),
        )
        .json(&json!({"data": {"code": app_code, "unitId": unit_id, "hostUri": host_uri}}));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;
    let body: Value = match serde_json::from_str(resp.text().as_str()) {
        Err(e) => return Err(format!("unexpected response: {}", e)),
        Ok(body) => body,
    };
    let password = match body["data"]["password"].as_str() {
        None => return Err(format!("no password: {}", body)),
        Some(password) => password.to_string(),
    };

    // The broker rejects members who are not the owner, and the resources must be kept.
    let uri = format!("/coremgr/api/v1/unit/{}", unit_id);
    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MEMBER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::BAD_REQUEST)?;
    expect(resp.text().contains("err_broker_not_unit_owner")).to_equal(true)?;
    runtime.block_on(async {
        application::check_queue(host_uri.as_str(), password.as_str(), unit_id, app_code).await
    })?;

    let vhost = mq::to_username(QueueType::Application, unit_id, app_code);
    expect(runtime.block_on(rabbitmq_vhost_exists(vhost.as_str()))?).to_equal(true)?;

    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_OWNER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;
    // Deleting the unit also deletes the vhosts of its applications and networks.
    expect(runtime.block_on(rabbitmq_vhost_exists(vhost.as_str()))?).to_equal(false)
}

/// Deleting users by coremgr deletes their units and message broker resources. Only users that can
/// delete users in auth can delete the units.
pub fn delete_user(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let auth_db = state.auth_db.as_ref().unwrap();
    let broker_db = state.broker_db.as_ref().unwrap();
    let host_uri = format!("amqp://{}", crate::TEST_MQ_HOST);
    let user_id = "user_delete";
    let unit_id = "unit_user_delete";
    let app_code = "user_delete";

    let user = create_user(user_id, Timestamp::now(), HashMap::new());
    let mut member_unit = create_unit("unit_user_member", "owner");
    member_unit.member_ids.push(user_id.to_string());
    if let Err(e) = runtime.block_on(async {
        auth_db.user().add(&user).await?;
        broker_db.unit().add(&create_unit(unit_id, user_id)).await?;
        broker_db.unit().add(&member_unit).await
    }) {
        return Err(format!("add user and unit error: {}", e));
    }
    let server = new_test_server(routes_state)?;
    let req = server
        .post("/coremgr/api/v1/application")
        .add_header(
            header::AUTHORIZATION,
            HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
        )
        .json(&json!({"data": {"code": app_code, "unitId": unit_id, "hostUri": host_uri}}));
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::OK)?;
    let body: Value = match serde_json::from_str(resp.text().as_str()) {
        Err(e) => return Err(format!("unexpected response: {}", e)),
        Ok(body) => body,
    };
    let password = match body["data"]["password"].as_str() {
        None => return Err(format!("no password: {}", body)),
        Some(password) => password.to_string(),
    };

    // Auth rejects non-administrators and the units are kept.
    let uri = format!("/coremgr/api/v1/user/{}", user_id);
    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_OWNER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::FORBIDDEN)?;
    runtime.block_on(async {
        application::check_queue(host_uri.as_str(), password.as_str(), unit_id, app_code).await
    })?;

    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)?;
    let cond = UnitQueryCond {
        unit_id: Some(unit_id),
        ..Default::default()
    };
    match runtime.block_on(async { broker_db.unit().get(&cond).await }) {
        Err(e) => return Err(format!("get unit error: {}", e)),
        Ok(unit) => expect(unit.is_none()).to_equal(true)?,
    }
    // The user is removed from members of other units.
    let cond = UnitQueryCond {
        unit_id: Some("unit_user_member"),
        ..Default::default()
    };
    match runtime.block_on(async { broker_db.unit().get(&cond).await }) {
        Err(e) => return Err(format!("get unit error: {}", e)),
        Ok(None) => return Err("member unit should exist".to_string()),
        Ok(Some(unit)) => expect(unit.member_ids).to_equal(vec!["owner".to_string()])?,
    }
    let result = runtime.block_on(async {
        application::check_queue(host_uri.as_str(), password.as_str(), unit_id, app_code).await
    });
    expect(result.is_err()).to_equal(true)?;

    // Deleting again is fine.
    let req = server.delete(uri.as_str()).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", TOKEN_MANAGER).as_str()).unwrap(),
    );
    let resp = runtime.block_on(async { req.await });
    expect(resp.status_code()).to_equal(StatusCode::NO_CONTENT)
}

/// The invitation and member APIs are bridged to the broker.
pub fn member_bridges(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let dataset = [
        (Method::POST, "/coremgr/api/v1/unit/id/invite"),
        (Method::GET, "/coremgr/api/v1/unit/id/invite/list"),
        (Method::DELETE, "/coremgr/api/v1/unit/id/invite/id"),
        (Method::POST, "/coremgr/api/v1/unit/join"),
        (Method::DELETE, "/coremgr/api/v1/unit/id/member/id"),
        (Method::DELETE, "/coremgr/api/v1/unit/member/id"),
    ];
    for (method, uri) in dataset {
        test_invalid_token(runtime, routes_state, method, uri)?;
    }
    Ok(())
}

/// To check if the vhost exists in RabbitMQ.
async fn rabbitmq_vhost_exists(vhost: &str) -> Result<bool, String> {
    let uri = format!("http://{}:15672/api/vhosts/{}", crate::TEST_MQ_HOST, vhost);
    let resp = match reqwest::Client::new()
        .get(uri)
        .basic_auth(crate::TEST_RABBITMQ_USER, Some(crate::TEST_RABBITMQ_PASS))
        .send()
        .await
    {
        Err(e) => return Err(format!("get vhost {} error: {}", vhost, e)),
        Ok(resp) => resp,
    };
    match resp.status() {
        reqwest::StatusCode::OK => Ok(true),
        reqwest::StatusCode::NOT_FOUND => Ok(false),
        status => Err(format!("get vhost {} status: {}", vhost, status)),
    }
}
