use axum::{
    Router,
    http::{HeaderValue, Method, StatusCode, header},
};
use axum_test::TestServer;
use jiff::{SignedDuration, Timestamp};
use laboratory::{SpecContext, expect};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use sylvia_iot_broker::{
    models::{
        member::Member,
        unit::QueryCond as UnitQueryCond,
        unit_invite::{QueryCond, UnitInvite},
    },
    routes,
};
use sylvia_iot_corelib::{err, strings};

use super::super::{
    super::libs::{add_unit_model, test_invalid_token},
    STATE, TOKEN_MANAGER, TOKEN_MEMBER, TOKEN_OWNER, TestState,
};

const NOT_UNIT_OWNER: &'static str = "err_broker_not_unit_owner";
const INVITE_INVALID: &'static str = "err_broker_invite_invalid";

pub fn post_invite(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let model = routes_state.model.unit_invite();

    add_unit_model(runtime, routes_state, "owner", vec!["member"], "owner")?;
    add_unit_model(runtime, routes_state, "manager", vec![], "manager")?;
    let server = new_server(routes_state);

    // Default values.
    let now = Timestamp::now();
    let (status, body) = send(
        runtime,
        &server,
        Method::POST,
        "/broker/api/v1/unit/owner/invite",
        TOKEN_OWNER,
        Some(json!({})),
    );
    expect(status).to_equal(StatusCode::OK)?;
    let code = body["data"]["code"].as_str().unwrap_or("").to_string();
    expect(code.len()).to_equal(64)?;
    let expired_at: Timestamp = match body["data"]["expiredAt"].as_str().unwrap_or("").parse() {
        Err(e) => return Err(format!("wrong expiredAt: {}", e)),
        Ok(time) => time,
    };
    let diff = expired_at - (now + SignedDuration::from_hours(7 * 24));
    expect(diff.as_secs().abs() < 5).to_equal(true)?;
    let invite = get_invite(runtime, routes_state, code.as_str())?;
    expect(invite.invite_id.as_str()).to_equal(body["data"]["inviteId"].as_str().unwrap_or(""))?;
    expect(invite.unit_id.as_str()).to_equal("owner")?;
    expect(invite.created_by.as_str()).to_equal("owner")?;
    expect(invite.max_uses).to_equal(1)?;
    expect(invite.remaining_uses).to_equal(1)?;

    // Specified values, and administrators can create invitations of any unit.
    let (status, body) = send(
        runtime,
        &server,
        Method::POST,
        "/broker/api/v1/unit/owner/invite",
        TOKEN_MANAGER,
        Some(json!({"data": {"expiresIn": 60, "maxUses": 3}})),
    );
    expect(status).to_equal(StatusCode::OK)?;
    let invite = get_invite(
        runtime,
        routes_state,
        body["data"]["code"].as_str().unwrap_or(""),
    )?;
    expect(invite.created_by.as_str()).to_equal("manager")?;
    expect(invite.max_uses).to_equal(3)?;
    let diff = invite.expired_at - invite.created_at;
    expect(diff.as_secs()).to_equal(60)?;

    // Permissions.
    let dataset = [
        (
            "/broker/api/v1/unit/owner/invite",
            TOKEN_MEMBER,
            400,
            NOT_UNIT_OWNER,
        ),
        (
            "/broker/api/v1/unit/manager/invite",
            TOKEN_OWNER,
            404,
            err::E_NOT_FOUND,
        ),
        (
            "/broker/api/v1/unit/none/invite",
            TOKEN_MANAGER,
            404,
            err::E_NOT_FOUND,
        ),
    ];
    for (uri, token, expect_status, expect_code) in dataset {
        let (status, body) = send(runtime, &server, Method::POST, uri, token, Some(json!({})));
        expect(status.as_u16()).to_equal(expect_status)?;
        expect(body["code"].as_str()).to_equal(Some(expect_code))?;
    }

    // Invalid parameters.
    let dataset = [
        json!({"data": {"expiresIn": 0}}),
        json!({"data": {"expiresIn": 30 * 86400 + 1}}),
        json!({"data": {"maxUses": 0}}),
        json!({"data": {"maxUses": 1001}}),
    ];
    for param in dataset {
        let (status, body) = send(
            runtime,
            &server,
            Method::POST,
            "/broker/api/v1/unit/owner/invite",
            TOKEN_OWNER,
            Some(param),
        );
        expect(status).to_equal(StatusCode::BAD_REQUEST)?;
        expect(body["code"].as_str()).to_equal(Some(err::E_PARAM))?;
    }

    // At most 100 active invitations. Expired ones are removed and used up ones are not counted.
    let now = Timestamp::now();
    for i in 0..98 {
        let invite = new_invite(format!("active{}", i).as_str(), "owner", now, 1);
        if let Err(e) = runtime.block_on(async { model.add(&invite).await }) {
            return Err(format!("add invite error: {}", e));
        }
    }
    let mut used = new_invite("used", "owner", now, 1);
    used.remaining_uses = 0;
    let mut expired = new_invite("expired", "owner", now, 1);
    expired.expired_at = now - SignedDuration::from_secs(1);
    if let Err(e) = runtime.block_on(async {
        model.add(&used).await?;
        model.add(&expired).await
    }) {
        return Err(format!("add invite error: {}", e));
    }
    let (status, body) = send(
        runtime,
        &server,
        Method::POST,
        "/broker/api/v1/unit/owner/invite",
        TOKEN_OWNER,
        Some(json!({})),
    );
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    expect(body["code"].as_str()).to_equal(Some(err::E_PARAM))?;
    match runtime.block_on(async { model.list("owner").await }) {
        Err(e) => Err(format!("list invite error: {}", e)),
        Ok(list) => {
            expect(list.len()).to_equal(101)?;
            expect(list.iter().any(|i| i.invite_id == "expired")).to_equal(false)
        }
    }
}

pub fn get_invite_list(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let model = routes_state.model.unit_invite();

    add_unit_model(runtime, routes_state, "owner", vec!["member"], "owner")?;
    add_unit_model(runtime, routes_state, "manager", vec![], "manager")?;
    let now = Timestamp::now();
    let invite1 = new_invite("invite1", "owner", now, 2);
    let invite2 = new_invite("invite2", "owner", now + SignedDuration::from_millis(1), 1);
    let invite3 = new_invite("invite3", "manager", now, 1);
    if let Err(e) = runtime.block_on(async {
        model.add(&invite1).await?;
        model.add(&invite2).await?;
        model.add(&invite3).await
    }) {
        return Err(format!("add invite error: {}", e));
    }
    let server = new_server(routes_state);

    for token in [TOKEN_OWNER, TOKEN_MANAGER] {
        let (status, body) = send(
            runtime,
            &server,
            Method::GET,
            "/broker/api/v1/unit/owner/invite/list",
            token,
            None,
        );
        expect(status).to_equal(StatusCode::OK)?;
        let list = body["data"].as_array().cloned().unwrap_or(vec![]);
        expect(list.len()).to_equal(2)?;
        expect(list[0]["inviteId"].as_str()).to_equal(Some("invite1"))?;
        expect(list[0]["createdAt"].as_str()).to_equal(Some(strings::time_str(&now).as_str()))?;
        expect(list[0]["expiredAt"].as_str())
            .to_equal(Some(strings::time_str(&invite1.expired_at).as_str()))?;
        expect(list[0]["createdBy"].as_str()).to_equal(Some("creator"))?;
        expect(list[0]["maxUses"].as_u64()).to_equal(Some(2))?;
        expect(list[0]["remainingUses"].as_u64()).to_equal(Some(2))?;
        expect(list[0].get("code").is_none()).to_equal(true)?;
        expect(list[1]["inviteId"].as_str()).to_equal(Some("invite2"))?;
    }

    let dataset = [
        (
            "/broker/api/v1/unit/owner/invite/list",
            TOKEN_MEMBER,
            400,
            NOT_UNIT_OWNER,
        ),
        (
            "/broker/api/v1/unit/manager/invite/list",
            TOKEN_OWNER,
            404,
            err::E_NOT_FOUND,
        ),
    ];
    for (uri, token, expect_status, expect_code) in dataset {
        let (status, body) = send(runtime, &server, Method::GET, uri, token, None);
        expect(status.as_u16()).to_equal(expect_status)?;
        expect(body["code"].as_str()).to_equal(Some(expect_code))?;
    }
    Ok(())
}

pub fn delete_invite(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let model = routes_state.model.unit_invite();

    add_unit_model(runtime, routes_state, "owner", vec!["member"], "owner")?;
    add_unit_model(runtime, routes_state, "manager", vec![], "manager")?;
    let now = Timestamp::now();
    if let Err(e) = runtime.block_on(async {
        model.add(&new_invite("invite1", "owner", now, 1)).await?;
        model.add(&new_invite("invite2", "owner", now, 1)).await
    }) {
        return Err(format!("add invite error: {}", e));
    }
    let server = new_server(routes_state);

    let dataset = [
        (
            "/broker/api/v1/unit/owner/invite/invite1",
            TOKEN_MEMBER,
            400,
            NOT_UNIT_OWNER,
        ),
        (
            "/broker/api/v1/unit/manager/invite/invite1",
            TOKEN_OWNER,
            404,
            err::E_NOT_FOUND,
        ),
        (
            "/broker/api/v1/unit/manager/invite/invite1",
            TOKEN_MANAGER,
            404,
            err::E_NOT_FOUND,
        ),
        (
            "/broker/api/v1/unit/owner/invite/none",
            TOKEN_OWNER,
            404,
            err::E_NOT_FOUND,
        ),
    ];
    for (uri, token, expect_status, expect_code) in dataset {
        let (status, body) = send(runtime, &server, Method::DELETE, uri, token, None);
        expect(status.as_u16()).to_equal(expect_status)?;
        expect(body["code"].as_str()).to_equal(Some(expect_code))?;
    }

    let uri = "/broker/api/v1/unit/owner/invite/invite1";
    let (status, _) = send(runtime, &server, Method::DELETE, uri, TOKEN_OWNER, None);
    expect(status).to_equal(StatusCode::NO_CONTENT)?;
    let (status, _) = send(runtime, &server, Method::DELETE, uri, TOKEN_OWNER, None);
    expect(status).to_equal(StatusCode::NOT_FOUND)?;
    match runtime.block_on(async { model.list("owner").await }) {
        Err(e) => return Err(format!("list invite error: {}", e)),
        Ok(list) => expect(list.len()).to_equal(1)?,
    }

    // Deleting the unit deletes its invitations.
    let (status, _) = send(
        runtime,
        &server,
        Method::DELETE,
        "/broker/api/v1/unit/owner",
        TOKEN_OWNER,
        None,
    );
    expect(status).to_equal(StatusCode::NO_CONTENT)?;
    match runtime.block_on(async { model.list("owner").await }) {
        Err(e) => Err(format!("list invite error: {}", e)),
        Ok(list) => expect(list.len()).to_equal(0),
    }
}

pub fn post_join(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let model = routes_state.model.unit_invite();

    add_unit_model(runtime, routes_state, "owner", vec![], "owner")?;
    let now = Timestamp::now();
    let mut expired = new_invite("expired", "owner", now, 1);
    expired.expired_at = now - SignedDuration::from_secs(1);
    if let Err(e) = runtime.block_on(async {
        model.add(&new_invite("once", "owner", now, 1)).await?;
        model.add(&new_invite("twice", "owner", now, 2)).await?;
        model.add(&expired).await?;
        model.add(&new_invite("no_unit", "none", now, 1)).await
    }) {
        return Err(format!("add invite error: {}", e));
    }
    let server = new_server(routes_state);
    let join = |token: &str, code: &str| {
        send(
            runtime,
            &server,
            Method::POST,
            "/broker/api/v1/unit/join",
            token,
            Some(json!({"data": {"code": code}})),
        )
    };

    let (status, body) = join(TOKEN_MEMBER, "once");
    expect(status).to_equal(StatusCode::OK)?;
    expect(body["data"]["unitId"].as_str()).to_equal(Some("owner"))?;
    expect(get_members(runtime, routes_state, "owner")?)
        .to_equal(vec!["owner".to_string(), "member".to_string()])?;
    expect(get_invite(runtime, routes_state, "once")?.remaining_uses).to_equal(0)?;

    // Members join again without using the invitation.
    let (status, _) = join(TOKEN_MEMBER, "twice");
    expect(status).to_equal(StatusCode::OK)?;
    expect(get_invite(runtime, routes_state, "twice")?.remaining_uses).to_equal(2)?;
    let (status, _) = join(TOKEN_MANAGER, "twice");
    expect(status).to_equal(StatusCode::OK)?;
    expect(get_invite(runtime, routes_state, "twice")?.remaining_uses).to_equal(1)?;
    expect(get_members(runtime, routes_state, "owner")?).to_equal(vec![
        "owner".to_string(),
        "member".to_string(),
        "manager".to_string(),
    ])?;

    // Used up, expired, invitations of deleted units and wrong codes are the same.
    for code in ["once", "expired", "no_unit", "wrong", ""] {
        let (status, body) = join(TOKEN_OWNER, code);
        expect(status).to_equal(StatusCode::BAD_REQUEST)?;
        expect(body["code"].as_str()).to_equal(Some(INVITE_INVALID))?;
    }
    let (status, body) = send(
        runtime,
        &server,
        Method::POST,
        "/broker/api/v1/unit/join",
        TOKEN_MEMBER,
        Some(json!({})),
    );
    expect(status).to_equal(StatusCode::BAD_REQUEST)?;
    expect(body["code"].as_str()).to_equal(Some(err::E_PARAM))
}

pub fn delete_member(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    add_unit_model(
        runtime,
        routes_state,
        "owner",
        vec!["member", "other"],
        "owner",
    )?;
    add_unit_model(runtime, routes_state, "manager", vec![], "manager")?;
    let server = new_server(routes_state);

    let dataset = [
        (
            "/broker/api/v1/unit/owner/member/other",
            TOKEN_MEMBER,
            400,
            NOT_UNIT_OWNER,
        ),
        (
            "/broker/api/v1/unit/owner/member/owner",
            TOKEN_OWNER,
            400,
            err::E_PARAM,
        ),
        (
            "/broker/api/v1/unit/owner/member/owner",
            TOKEN_MANAGER,
            400,
            err::E_PARAM,
        ),
        (
            "/broker/api/v1/unit/owner/member/none",
            TOKEN_OWNER,
            404,
            err::E_NOT_FOUND,
        ),
        (
            "/broker/api/v1/unit/manager/member/manager",
            TOKEN_OWNER,
            404,
            err::E_NOT_FOUND,
        ),
        (
            "/broker/api/v1/unit/manager/member/owner",
            TOKEN_OWNER,
            404,
            err::E_NOT_FOUND,
        ),
        (
            "/broker/api/v1/unit/none/member/owner",
            TOKEN_MANAGER,
            404,
            err::E_NOT_FOUND,
        ),
    ];
    for (uri, token, expect_status, expect_code) in dataset {
        let (status, body) = send(runtime, &server, Method::DELETE, uri, token, None);
        expect(status.as_u16()).to_equal(expect_status)?;
        expect(body["code"].as_str()).to_equal(Some(expect_code))?;
    }

    // The owner removes a member, and a member leaves.
    let uri = "/broker/api/v1/unit/owner/member/other";
    let (status, _) = send(runtime, &server, Method::DELETE, uri, TOKEN_OWNER, None);
    expect(status).to_equal(StatusCode::NO_CONTENT)?;
    expect(get_members(runtime, routes_state, "owner")?)
        .to_equal(vec!["owner".to_string(), "member".to_string()])?;
    let uri = "/broker/api/v1/unit/owner/member/member";
    let (status, _) = send(runtime, &server, Method::DELETE, uri, TOKEN_MEMBER, None);
    expect(status).to_equal(StatusCode::NO_CONTENT)?;
    expect(get_members(runtime, routes_state, "owner")?).to_equal(vec!["owner".to_string()])?;
    let (status, _) = send(runtime, &server, Method::DELETE, uri, TOKEN_MEMBER, None);
    expect(status).to_equal(StatusCode::NOT_FOUND)?;
    Ok(())
}

pub fn delete_member_user(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    add_unit_model(runtime, routes_state, "owner", vec!["member"], "owner")?;
    add_unit_model(runtime, routes_state, "manager", vec!["member"], "manager")?;
    add_unit_model(runtime, routes_state, "member", vec!["owner"], "member")?;
    let server = new_server(routes_state);

    let uri = "/broker/api/v1/unit/member/member";
    let (status, body) = send(runtime, &server, Method::DELETE, uri, TOKEN_OWNER, None);
    expect(status).to_equal(StatusCode::FORBIDDEN)?;
    expect(body["code"].as_str()).to_equal(Some(err::E_PERM))?;
    let (status, _) = send(runtime, &server, Method::DELETE, uri, TOKEN_MANAGER, None);
    expect(status).to_equal(StatusCode::NO_CONTENT)?;
    expect(get_members(runtime, routes_state, "owner")?).to_equal(vec!["owner".to_string()])?;
    expect(get_members(runtime, routes_state, "manager")?).to_equal(vec!["manager".to_string()])?;
    expect(get_members(runtime, routes_state, "member")?)
        .to_equal(vec!["member".to_string(), "owner".to_string()])
}

pub fn get_unit_members(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    add_unit_model(
        runtime,
        routes_state,
        "owner",
        vec!["member", "other"],
        "owner",
    )?;
    save_snapshot(runtime, routes_state, "member", "old")?;
    let server = new_server(routes_state);
    let uri = "/broker/api/v1/unit/owner";

    // Non-members do not save their snapshots.
    let (status, body) = send(runtime, &server, Method::GET, uri, TOKEN_MANAGER, None);
    expect(status).to_equal(StatusCode::OK)?;
    expect(body["data"]["memberIds"].clone()).to_equal(json!(["owner", "member", "other"]))?;
    expect(body["data"]["members"].clone()).to_equal(json!([
        {"userId": "owner", "account": null, "name": null},
        {"userId": "member", "account": "old", "name": "old"},
        {"userId": "other", "account": null, "name": null},
    ]))?;
    expect(get_snapshot(runtime, routes_state, "manager")?).to_equal(None)?;

    // Members refresh their snapshots.
    let (status, body) = send(runtime, &server, Method::GET, uri, TOKEN_MEMBER, None);
    expect(status).to_equal(StatusCode::OK)?;
    expect(body["data"]["members"].clone()).to_equal(json!([
        {"userId": "owner", "account": null, "name": null},
        {"userId": "member", "account": "member", "name": "member"},
        {"userId": "other", "account": null, "name": null},
    ]))?;

    // The unit list refreshes the snapshot too and does not contain members.
    let uri = "/broker/api/v1/unit/list";
    let (status, body) = send(runtime, &server, Method::GET, uri, TOKEN_OWNER, None);
    expect(status).to_equal(StatusCode::OK)?;
    expect(body["data"][0]["members"].is_null()).to_equal(true)?;
    expect(get_snapshot(runtime, routes_state, "owner")?)
        .to_equal(Some(("owner".to_string(), "owner".to_string())))?;
    let (status, _) = send(runtime, &server, Method::GET, uri, TOKEN_MANAGER, None);
    expect(status).to_equal(StatusCode::OK)?;
    expect(get_snapshot(runtime, routes_state, "manager")?).to_equal(None)
}

pub fn save_members(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();
    let server = new_server(routes_state);
    let snapshot = |user_id: &str| Some((user_id.to_string(), user_id.to_string()));

    // The owner who creates the unit.
    let uri = "/broker/api/v1/unit";
    let body = json!({"data": {"code": "owner"}});
    let (status, _) = send(runtime, &server, Method::POST, uri, TOKEN_OWNER, Some(body));
    expect(status).to_equal(StatusCode::OK)?;
    expect(get_snapshot(runtime, routes_state, "owner")?).to_equal(snapshot("owner"))?;

    // The owner that managers specify.
    let body = json!({"data": {"code": "manager", "ownerId": "member"}});
    let (status, body) = send(
        runtime,
        &server,
        Method::POST,
        uri,
        TOKEN_MANAGER,
        Some(body),
    );
    expect(status).to_equal(StatusCode::OK)?;
    expect(get_snapshot(runtime, routes_state, "member")?).to_equal(snapshot("member"))?;
    expect(get_snapshot(runtime, routes_state, "manager")?).to_equal(None)?;
    let unit_id = match body["data"]["unitId"].as_str() {
        None => return Err("no unit ID".to_string()),
        Some(unit_id) => unit_id.to_string(),
    };

    // The owner and members that managers specify.
    del_snapshot(runtime, routes_state, "member")?;
    let uri = format!("/broker/api/v1/unit/{}", unit_id);
    let body = json!({"data": {"ownerId": "manager", "memberIds": ["owner"]}});
    let (status, _) = send(
        runtime,
        &server,
        Method::PATCH,
        &uri,
        TOKEN_MANAGER,
        Some(body),
    );
    expect(status).to_equal(StatusCode::NO_CONTENT)?;
    expect(get_snapshot(runtime, routes_state, "manager")?).to_equal(snapshot("manager"))?;
    expect(get_snapshot(runtime, routes_state, "member")?).to_equal(None)?;

    // Users who join the unit.
    let now = Timestamp::now();
    let invite = new_invite("join", unit_id.as_str(), now, 1);
    if let Err(e) = runtime.block_on(async { routes_state.model.unit_invite().add(&invite).await })
    {
        return Err(format!("add invite error: {}", e));
    }
    let uri = "/broker/api/v1/unit/join";
    let body = json!({"data": {"code": "join"}});
    let (status, _) = send(
        runtime,
        &server,
        Method::POST,
        uri,
        TOKEN_MEMBER,
        Some(body),
    );
    expect(status).to_equal(StatusCode::OK)?;
    expect(get_snapshot(runtime, routes_state, "member")?).to_equal(snapshot("member"))?;

    // Removing the user from all units deletes the snapshot.
    let uri = "/broker/api/v1/unit/member/member";
    let (status, _) = send(runtime, &server, Method::DELETE, uri, TOKEN_MANAGER, None);
    expect(status).to_equal(StatusCode::NO_CONTENT)?;
    expect(get_snapshot(runtime, routes_state, "member")?).to_equal(None)
}

pub fn invalid_token(context: &mut SpecContext<TestState>) -> Result<(), String> {
    let state = context.state.borrow();
    let state = state.get(STATE).unwrap();
    let runtime = state.runtime.as_ref().unwrap();
    let routes_state = state.routes_state.as_ref().unwrap();

    let dataset = [
        (Method::POST, "/broker/api/v1/unit/id/invite"),
        (Method::GET, "/broker/api/v1/unit/id/invite/list"),
        (Method::DELETE, "/broker/api/v1/unit/id/invite/id"),
        (Method::POST, "/broker/api/v1/unit/join"),
        (Method::DELETE, "/broker/api/v1/unit/id/member/id"),
        (Method::DELETE, "/broker/api/v1/unit/member/id"),
    ];
    for (method, uri) in dataset {
        test_invalid_token(runtime, routes_state, method, uri)?;
    }
    Ok(())
}

fn new_server(state: &routes::State) -> TestServer {
    TestServer::new(Router::new().merge(routes::new_service(state)))
}

/// To send the request and returns the status code and the JSON body (`null` for no body).
fn send(
    runtime: &Runtime,
    server: &TestServer,
    method: Method,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = server.method(method, uri).add_header(
        header::AUTHORIZATION,
        HeaderValue::from_str(format!("Bearer {}", token).as_str()).unwrap(),
    );
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = runtime.block_on(async { req.await });
    let body = serde_json::from_str(resp.text().as_str()).unwrap_or(Value::Null);
    (resp.status_code(), body)
}

/// To get the invitation by the code.
fn get_invite(runtime: &Runtime, state: &routes::State, code: &str) -> Result<UnitInvite, String> {
    let hash = strings::sha256_hex(code);
    let cond = QueryCond {
        code_hash: Some(hash.as_str()),
        ..Default::default()
    };
    match runtime.block_on(async { state.model.unit_invite().get(&cond).await }) {
        Err(e) => Err(format!("get invite error: {}", e)),
        Ok(None) => Err(format!("no invite of code {}", code)),
        Ok(Some(invite)) => Ok(invite),
    }
}

fn get_members(
    runtime: &Runtime,
    state: &routes::State,
    unit_id: &str,
) -> Result<Vec<String>, String> {
    let cond = UnitQueryCond {
        unit_id: Some(unit_id),
        ..Default::default()
    };
    match runtime.block_on(async { state.model.unit().get(&cond).await }) {
        Err(e) => Err(format!("get unit error: {}", e)),
        Ok(None) => Err(format!("no unit {}", unit_id)),
        Ok(Some(unit)) => Ok(unit.member_ids),
    }
}

/// To get the account and the name of the member snapshot.
fn get_snapshot(
    runtime: &Runtime,
    state: &routes::State,
    user_id: &str,
) -> Result<Option<(String, String)>, String> {
    match runtime.block_on(async { state.model.member().get(user_id).await }) {
        Err(e) => Err(format!("get member error: {}", e)),
        Ok(member) => Ok(member.map(|m| (m.account, m.name))),
    }
}

/// To save the member snapshot with the same account and name.
fn save_snapshot(
    runtime: &Runtime,
    state: &routes::State,
    user_id: &str,
    value: &str,
) -> Result<(), String> {
    let member = Member {
        user_id: user_id.to_string(),
        account: value.to_string(),
        name: value.to_string(),
        modified_at: Timestamp::now(),
    };
    match runtime.block_on(async { state.model.member().upsert(&member).await }) {
        Err(e) => Err(format!("upsert member error: {}", e)),
        Ok(_) => Ok(()),
    }
}

fn del_snapshot(runtime: &Runtime, state: &routes::State, user_id: &str) -> Result<(), String> {
    match runtime.block_on(async { state.model.member().del(user_id).await }) {
        Err(e) => Err(format!("del member error: {}", e)),
        Ok(_) => Ok(()),
    }
}

/// Creates an invitation that expires after 1 hour. The code is the same as the ID.
fn new_invite(invite_id: &str, unit_id: &str, created_at: Timestamp, max_uses: u64) -> UnitInvite {
    UnitInvite {
        invite_id: invite_id.to_string(),
        unit_id: unit_id.to_string(),
        code_hash: strings::sha256_hex(invite_id),
        created_at,
        expired_at: created_at + SignedDuration::from_hours(1),
        created_by: "creator".to_string(),
        max_uses,
        remaining_uses: max_uses,
    }
}
