//! The telemetry settings APIs of this process for administrators.

use std::collections::HashMap;

use axum::{Router, http::Method, routing};

use sylvia_iot_corelib::{role::Role, telemetry};

use super::{
    State,
    oauth2::middleware::{AuthService, RoleScopeType},
};

/// To register `GET/PATCH` of the telemetry settings with the specified path. Only administrators
/// can use the APIs.
pub fn new_service(path: &str, state: &State) -> Router {
    let mut role_scopes: HashMap<Method, RoleScopeType> = HashMap::new();
    role_scopes.insert(Method::GET, (vec![Role::ADMIN], vec![]));
    role_scopes.insert(Method::PATCH, (vec![Role::ADMIN], vec![]));
    Router::new().route(
        path,
        routing::get(telemetry::get_settings_handler)
            .patch(telemetry::patch_settings_handler)
            .layer(AuthService::new(&state.model, role_scopes)),
    )
}
