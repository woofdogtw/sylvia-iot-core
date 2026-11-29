use std::collections::HashMap;

use axum::{Router, http::Method, routing};

use sylvia_iot_corelib::role::Role;

use super::super::{
    State,
    middleware::{AuthService, RoleScopeType},
};

mod api;
mod member;
mod request;
mod response;
pub use api::{init, new_ctrl_receiver, new_ctrl_sender};

pub fn new_service(scope_path: &str, state: &State) -> Router {
    let mut role_scopes_root: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_count: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_list: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_param: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_user: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_invite: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_invite_list: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_invite_param: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_join: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_member: HashMap<Method, RoleScopeType> = HashMap::new();
    let mut role_scopes_member_user: HashMap<Method, RoleScopeType> = HashMap::new();

    match state.api_scopes.get("unit.post") {
        None => {
            role_scopes_root.insert(Method::POST, (vec![], vec![]));
        }
        Some(scopes) => {
            role_scopes_root.insert(Method::POST, (vec![], scopes.clone()));
        }
    }
    match state.api_scopes.get("unit.get") {
        None => {
            role_scopes_count.insert(Method::GET, (vec![], vec![]));
            role_scopes_list.insert(Method::GET, (vec![], vec![]));
            role_scopes_param.insert(Method::GET, (vec![], vec![]));
        }
        Some(scopes) => {
            role_scopes_count.insert(Method::GET, (vec![], scopes.clone()));
            role_scopes_list.insert(Method::GET, (vec![], scopes.clone()));
            role_scopes_param.insert(Method::GET, (vec![], scopes.clone()));
        }
    }
    match state.api_scopes.get("unit.patch") {
        None => {
            role_scopes_param.insert(Method::PATCH, (vec![], vec![]));
        }
        Some(scopes) => {
            role_scopes_param.insert(Method::PATCH, (vec![], scopes.clone()));
        }
    }
    match state.api_scopes.get("unit.delete") {
        None => {
            role_scopes_param.insert(Method::DELETE, (vec![], vec![]));
        }
        Some(scopes) => {
            role_scopes_param.insert(Method::DELETE, (vec![], scopes.clone()));
        }
    }
    match state.api_scopes.get("unit.delete.user") {
        None => {
            role_scopes_user.insert(Method::DELETE, (vec![Role::ADMIN, Role::MANAGER], vec![]));
        }
        Some(scopes) => {
            role_scopes_user.insert(
                Method::DELETE,
                (vec![Role::ADMIN, Role::MANAGER], scopes.clone()),
            );
        }
    }

    let scopes = |key: &str| state.api_scopes.get(key).cloned().unwrap_or_default();
    role_scopes_invite.insert(Method::POST, (vec![], scopes("unit.invite.post")));
    role_scopes_invite_list.insert(Method::GET, (vec![], scopes("unit.invite.get")));
    role_scopes_invite_param.insert(Method::DELETE, (vec![], scopes("unit.invite.delete")));
    role_scopes_join.insert(Method::POST, (vec![], scopes("unit.join.post")));
    role_scopes_member.insert(Method::DELETE, (vec![], scopes("unit.member.delete")));
    role_scopes_member_user.insert(
        Method::DELETE,
        (
            vec![Role::ADMIN, Role::MANAGER],
            scopes("unit.member.delete.user"),
        ),
    );

    let auth_uri = format!("{}/api/v1/auth/tokeninfo", state.auth_base.as_str());
    Router::new().nest(
        scope_path,
        Router::new()
            .route(
                "/",
                routing::post(api::post_unit).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_root,
                )),
            )
            .route(
                "/count",
                routing::get(api::get_unit_count).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_count,
                )),
            )
            .route(
                "/list",
                routing::get(api::get_unit_list).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_list,
                )),
            )
            .route(
                "/{unit_id}",
                routing::get(api::get_unit)
                    .patch(api::patch_unit)
                    .delete(api::delete_unit)
                    .layer(AuthService::new(
                        state.client.clone(),
                        auth_uri.clone(),
                        role_scopes_param,
                    )),
            )
            .route(
                "/user/{user_id}",
                routing::delete(api::delete_unit_user).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_user,
                )),
            )
            .route(
                "/join",
                routing::post(member::post_unit_join).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_join,
                )),
            )
            .route(
                "/member/{user_id}",
                routing::delete(member::delete_unit_member_user).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_member_user,
                )),
            )
            .route(
                "/{unit_id}/invite",
                routing::post(member::post_unit_invite).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_invite,
                )),
            )
            .route(
                "/{unit_id}/invite/list",
                routing::get(member::get_unit_invite_list).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_invite_list,
                )),
            )
            .route(
                "/{unit_id}/invite/{invite_id}",
                routing::delete(member::delete_unit_invite).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_invite_param,
                )),
            )
            .route(
                "/{unit_id}/member/{user_id}",
                routing::delete(member::delete_unit_member).layer(AuthService::new(
                    state.client.clone(),
                    auth_uri.clone(),
                    role_scopes_member,
                )),
            )
            .with_state(state.clone()),
    )
}
