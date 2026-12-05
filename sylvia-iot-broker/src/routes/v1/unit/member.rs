//! Handlers of unit invitations and members.

use axum::{Extension, extract::State, http::StatusCode, response::IntoResponse};
use jiff::{SignedDuration, Timestamp};
use tracing::error;

use sylvia_iot_corelib::{
    err::ErrResp,
    http::{Json, Path},
    strings::{self, time_str},
};

use super::{
    super::{
        super::{ErrReq, State as AppState, middleware::GetTokenInfoData},
        lib::check_unit,
    },
    request, response,
};
use crate::models::{
    member::Member,
    unit::QueryCond as UnitQueryCond,
    unit_invite::{QueryCond, UnitInvite},
};

const ID_RAND_LEN: usize = 8;
const CODE_LEN: usize = 64;
const EXPIRES_IN_DEFAULT: u64 = 7 * 86400;
const EXPIRES_IN_MAX: u64 = 30 * 86400;
const MAX_USES_DEFAULT: u64 = 1;
const MAX_USES_MAX: u64 = 1000;
/// Maximum active invitations of one unit.
const ACTIVE_INVITES_MAX: usize = 100;

/// `POST /{base}/api/v1/unit/{unitId}/invite`
pub async fn post_unit_invite(
    State(state): State<AppState>,
    Extension(token_info): Extension<GetTokenInfoData>,
    Path(param): Path<request::UnitIdPath>,
    Json(body): Json<request::PostUnitInviteBody>,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "post_unit_invite";

    let user_id = token_info.user_id.as_str();
    let roles = &token_info.roles;
    let unit_id = param.unit_id.as_str();

    let expires_in = body.data.expires_in.unwrap_or(EXPIRES_IN_DEFAULT);
    if expires_in == 0 || expires_in > EXPIRES_IN_MAX {
        let e = format!("`expiresIn` must be 1~{}", EXPIRES_IN_MAX);
        return Err(ErrResp::ErrParam(Some(e)));
    }
    let max_uses = body.data.max_uses.unwrap_or(MAX_USES_DEFAULT);
    if max_uses == 0 || max_uses > MAX_USES_MAX {
        let e = format!("`maxUses` must be 1~{}", MAX_USES_MAX);
        return Err(ErrResp::ErrParam(Some(e)));
    }
    if check_unit(FN_NAME, user_id, roles, unit_id, true, &state)
        .await?
        .is_none()
    {
        return Err(ErrResp::ErrNotFound(None));
    }

    // Remove expired invitations before counting active ones.
    let now = Timestamp::now();
    let cond = QueryCond {
        unit_id: Some(unit_id),
        expired_before: Some(now),
        ..Default::default()
    };
    if let Err(e) = state.model.unit_invite().del(&cond).await {
        error!("[{}] del expired error: {}", FN_NAME, e);
        return Err(ErrResp::ErrDb(Some(e.to_string())));
    }
    let active = match state.model.unit_invite().list(unit_id).await {
        Err(e) => {
            error!("[{}] list error: {}", FN_NAME, e);
            return Err(ErrResp::ErrDb(Some(e.to_string())));
        }
        Ok(list) => list.iter().filter(|i| i.remaining_uses > 0).count(),
    };
    if active >= ACTIVE_INVITES_MAX {
        let e = format!("at most {} active invitations", ACTIVE_INVITES_MAX);
        return Err(ErrResp::ErrParam(Some(e)));
    }

    let code = strings::randomstring(CODE_LEN);
    let invite = UnitInvite {
        invite_id: strings::random_id(&now, ID_RAND_LEN),
        unit_id: unit_id.to_string(),
        code_hash: strings::sha256_hex(code.as_str()),
        created_at: now,
        expired_at: now + SignedDuration::from_secs(expires_in as i64),
        created_by: user_id.to_string(),
        max_uses,
        remaining_uses: max_uses,
    };
    if let Err(e) = state.model.unit_invite().add(&invite).await {
        error!("[{}] add error: {}", FN_NAME, e);
        return Err(ErrResp::ErrDb(Some(e.to_string())));
    }
    Ok(Json(response::PostUnitInvite {
        data: response::PostUnitInviteData {
            invite_id: invite.invite_id,
            code,
            expired_at: time_str(&invite.expired_at),
        },
    }))
}

/// `GET /{base}/api/v1/unit/{unitId}/invite/list`
pub async fn get_unit_invite_list(
    State(state): State<AppState>,
    Extension(token_info): Extension<GetTokenInfoData>,
    Path(param): Path<request::UnitIdPath>,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "get_unit_invite_list";

    let user_id = token_info.user_id.as_str();
    let roles = &token_info.roles;
    let unit_id = param.unit_id.as_str();

    if check_unit(FN_NAME, user_id, roles, unit_id, true, &state)
        .await?
        .is_none()
    {
        return Err(ErrResp::ErrNotFound(None));
    }
    match state.model.unit_invite().list(unit_id).await {
        Err(e) => {
            error!("[{}] list error: {}", FN_NAME, e);
            Err(ErrResp::ErrDb(Some(e.to_string())))
        }
        Ok(list) => Ok(Json(response::GetUnitInviteList {
            data: list
                .into_iter()
                .map(|invite| response::GetUnitInviteData {
                    invite_id: invite.invite_id,
                    created_at: time_str(&invite.created_at),
                    expired_at: time_str(&invite.expired_at),
                    created_by: invite.created_by,
                    max_uses: invite.max_uses,
                    remaining_uses: invite.remaining_uses,
                })
                .collect(),
        })),
    }
}

/// `DELETE /{base}/api/v1/unit/{unitId}/invite/{inviteId}`
pub async fn delete_unit_invite(
    State(state): State<AppState>,
    Extension(token_info): Extension<GetTokenInfoData>,
    Path(param): Path<request::InviteIdPath>,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "delete_unit_invite";

    let user_id = token_info.user_id.as_str();
    let roles = &token_info.roles;
    let unit_id = param.unit_id.as_str();

    if check_unit(FN_NAME, user_id, roles, unit_id, true, &state)
        .await?
        .is_none()
    {
        return Err(ErrResp::ErrNotFound(None));
    }
    let cond = QueryCond {
        invite_id: Some(param.invite_id.as_str()),
        unit_id: Some(unit_id),
        ..Default::default()
    };
    match state.model.unit_invite().get(&cond).await {
        Err(e) => {
            error!("[{}] get error: {}", FN_NAME, e);
            return Err(ErrResp::ErrDb(Some(e.to_string())));
        }
        Ok(None) => return Err(ErrResp::ErrNotFound(None)),
        Ok(Some(_)) => (),
    }
    if let Err(e) = state.model.unit_invite().del(&cond).await {
        error!("[{}] del error: {}", FN_NAME, e);
        return Err(ErrResp::ErrDb(Some(e.to_string())));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /{base}/api/v1/unit/join`
pub async fn post_unit_join(
    State(state): State<AppState>,
    Extension(token_info): Extension<GetTokenInfoData>,
    Json(body): Json<request::PostUnitJoinBody>,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "post_unit_join";

    let user_id = token_info.user_id.as_str();
    let account = token_info.account.as_str();
    let name = token_info.name.as_str();
    let invalid = || ErrResp::Custom(ErrReq::INVITE_INVALID.0, ErrReq::INVITE_INVALID.1, None);

    let code_hash = strings::sha256_hex(body.data.code.as_str());
    let cond = QueryCond {
        code_hash: Some(code_hash.as_str()),
        ..Default::default()
    };
    let invite = match state.model.unit_invite().get(&cond).await {
        Err(e) => {
            error!("[{}] get error: {}", FN_NAME, e);
            return Err(ErrResp::ErrDb(Some(e.to_string())));
        }
        Ok(None) => return Err(invalid()),
        Ok(Some(invite)) => invite,
    };
    let unit_id = invite.unit_id.as_str();
    let now = Timestamp::now();
    if invite.expired_at <= now || invite.remaining_uses == 0 {
        return Err(invalid());
    }
    let cond = UnitQueryCond {
        unit_id: Some(unit_id),
        ..Default::default()
    };
    let unit = match state.model.unit().get(&cond).await {
        Err(e) => {
            error!("[{}] get unit error: {}", FN_NAME, e);
            return Err(ErrResp::ErrDb(Some(e.to_string())));
        }
        Ok(None) => return Err(invalid()),
        Ok(Some(unit)) => unit,
    };

    // Members keep the invitation unused.
    if !unit.member_ids.iter().any(|id| id == user_id) {
        match state
            .model
            .unit_invite()
            .use_once(invite.invite_id.as_str(), now)
            .await
        {
            Err(e) => {
                error!("[{}] use invitation error: {}", FN_NAME, e);
                return Err(ErrResp::ErrDb(Some(e.to_string())));
            }
            Ok(false) => return Err(invalid()),
            Ok(true) => (),
        }
        if let Err(e) = state.model.unit().add_member(unit_id, user_id, now).await {
            error!("[{}] add member error: {}", FN_NAME, e);
            return Err(ErrResp::ErrDb(Some(e.to_string())));
        }
    }
    refresh_member(FN_NAME, &state, user_id, account, name).await;
    Ok(Json(response::PostUnitJoin {
        data: response::PostUnitJoinData {
            unit_id: unit.unit_id,
        },
    }))
}

/// `DELETE /{base}/api/v1/unit/{unitId}/member/{userId}`
///
/// Members can remove themselves to leave the unit.
pub async fn delete_unit_member(
    State(state): State<AppState>,
    Extension(token_info): Extension<GetTokenInfoData>,
    Path(param): Path<request::MemberIdPath>,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "delete_unit_member";

    let user_id = token_info.user_id.as_str();
    let roles = &token_info.roles;
    let unit_id = param.unit_id.as_str();
    let member_id = param.user_id.as_str();

    let only_owner = member_id != user_id;
    let unit = match check_unit(FN_NAME, user_id, roles, unit_id, only_owner, &state).await? {
        None => return Err(ErrResp::ErrNotFound(None)),
        Some(unit) => unit,
    };
    if unit.owner_id == member_id {
        return Err(ErrResp::ErrParam(Some(
            "cannot remove the owner".to_string(),
        )));
    } else if !unit.member_ids.iter().any(|id| id == member_id) {
        return Err(ErrResp::ErrNotFound(None));
    }
    let now = Timestamp::now();
    if let Err(e) = state
        .model
        .unit()
        .del_member(Some(unit_id), member_id, now)
        .await
    {
        error!("[{}] del member error: {}", FN_NAME, e);
        return Err(ErrResp::ErrDb(Some(e.to_string())));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /{base}/api/v1/unit/member/{userId}`
///
/// To remove the user from members of all units. Units owned by the user are not changed.
pub async fn delete_unit_member_user(
    State(state): State<AppState>,
    Path(param): Path<request::UserIdPath>,
) -> impl IntoResponse {
    const FN_NAME: &'static str = "delete_unit_member_user";

    let now = Timestamp::now();
    if let Err(e) = state
        .model
        .unit()
        .del_member(None, param.user_id.as_str(), now)
        .await
    {
        error!("[{}] del member error: {}", FN_NAME, e);
        return Err(ErrResp::ErrDb(Some(e.to_string())));
    }
    if let Err(e) = state.model.member().del(param.user_id.as_str()).await {
        error!("[{}] del member snapshot error: {}", FN_NAME, e);
        return Err(ErrResp::ErrDb(Some(e.to_string())));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// To save the account snapshot of the member. Errors are only logged.
pub(super) async fn save_member(
    fn_name: &str,
    state: &AppState,
    user_id: &str,
    account: &str,
    name: &str,
) {
    let member = Member {
        user_id: user_id.to_string(),
        account: account.to_string(),
        name: name.to_string(),
        modified_at: Timestamp::now(),
    };
    if let Err(e) = state.model.member().upsert(&member).await {
        error!("[{}] upsert member snapshot error: {}", fn_name, e);
    }
}

/// To save the account snapshot of the member if it is missing or changed.
pub(super) async fn refresh_member(
    fn_name: &str,
    state: &AppState,
    user_id: &str,
    account: &str,
    name: &str,
) {
    match state.model.member().get(user_id).await {
        Err(e) => {
            error!("[{}] get member snapshot error: {}", fn_name, e);
            return;
        }
        Ok(Some(member)) if member.account == account && member.name == name => return,
        Ok(_) => (),
    }
    save_member(fn_name, state, user_id, account, name).await;
}
