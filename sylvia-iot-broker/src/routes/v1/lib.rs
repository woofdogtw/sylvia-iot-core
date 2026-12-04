use std::collections::HashMap;

use tracing::error;
use url::Url;

use sylvia_iot_corelib::{err::ErrResp, role::Role};

use super::super::{ErrReq, State as AppState};
use crate::models::{
    application::{Application, QueryCond as ApplicationQueryCond},
    device::{Device, QueryCond as DeviceQueryCond},
    network::{Network, QueryCond as NetworkQueryCond},
    unit::{QueryCond as UnitQueryCond, Unit},
};

/// To check if the user ID can access the unit. Choose `only_owner` to check if the user is the
/// owner or one of members.
///
/// # Errors
///
/// Returns Ok if the unit is found or not. Returns `err_broker_not_unit_owner` if `only_owner` is
/// set and the user is a member but not the owner. Otherwise errors will be returned.
pub async fn check_unit(
    fn_name: &str,
    user_id: &str,
    roles: &HashMap<String, bool>,
    unit_id: &str,
    only_owner: bool,
    state: &AppState,
) -> Result<Option<Unit>, ErrResp> {
    let mut cond = UnitQueryCond {
        unit_id: Some(unit_id),
        ..Default::default()
    };
    if !Role::is_role(roles, Role::ADMIN) && !Role::is_role(roles, Role::MANAGER) {
        cond.member_id = Some(user_id);
    }
    let unit = match state.model.unit().get(&cond).await {
        Err(e) => {
            error!("[{}] check unit error: {}", fn_name, e);
            return Err(ErrResp::ErrDb(Some(format!("check unit error: {}", e))));
        }
        Ok(unit) => unit,
    };
    match unit {
        Some(unit) if only_owner && cond.member_id.is_some() && unit.owner_id != user_id => Err(
            ErrResp::Custom(ErrReq::NOT_UNIT_OWNER.0, ErrReq::NOT_UNIT_OWNER.1, None),
        ),
        _ => Ok(unit),
    }
}

/// To check if the user ID can access the application. Choose `only_owner` to check if the user is
/// the unit owner or one of unit members.
///
/// # Errors
///
/// Returns Ok if the application is found or not. Otherwise errors will be returned.
pub async fn check_application(
    fn_name: &str,
    application_id: &str,
    user_id: &str,
    only_owner: bool, // to check if this `user_id` is the owner.
    roles: &HashMap<String, bool>,
    state: &AppState,
) -> Result<Option<Application>, ErrResp> {
    let cond = ApplicationQueryCond {
        application_id: Some(application_id),
        ..Default::default()
    };
    let application = match state.model.application().get(&cond).await {
        Err(e) => {
            error!("[{}] get error: {}", fn_name, e);
            return Err(ErrResp::ErrDb(Some(e.to_string())));
        }
        Ok(application) => match application {
            None => return Ok(None),
            Some(application) => application,
        },
    };
    if Role::is_role(roles, Role::ADMIN) || Role::is_role(roles, Role::MANAGER) {
        return Ok(Some(application));
    }
    let unit_id = application.unit_id.as_str();
    match check_unit(fn_name, user_id, &roles, unit_id, only_owner, &state).await? {
        None => Ok(None),
        Some(_) => Ok(Some(application)),
    }
}

/// To check if the user ID can access the network. Choose `only_owner` to check if the user is the
/// unit owner or one of unit members.
///
/// # Errors
///
/// Returns OK if the network is found or not. Otherwise errors will be returned.
pub async fn check_network(
    fn_name: &str,
    network_id: &str,
    user_id: &str,
    only_owner: bool, // to check if this `user_id` is the owner.
    roles: &HashMap<String, bool>,
    state: &AppState,
) -> Result<Option<Network>, ErrResp> {
    let cond = NetworkQueryCond {
        network_id: Some(network_id),
        ..Default::default()
    };
    let network = match state.model.network().get(&cond).await {
        Err(e) => {
            error!("[{}] get error: {}", fn_name, e);
            return Err(ErrResp::ErrDb(Some(e.to_string())));
        }
        Ok(network) => match network {
            None => return Ok(None),
            Some(network) => network,
        },
    };
    if Role::is_role(roles, Role::ADMIN) || Role::is_role(roles, Role::MANAGER) {
        return Ok(Some(network));
    }
    let unit_id = match network.unit_id.as_ref() {
        None => return Ok(None),
        Some(unit_id) => unit_id.as_str(),
    };
    match check_unit(fn_name, user_id, &roles, unit_id, only_owner, &state).await? {
        None => Ok(None),
        Some(_) => Ok(Some(network)),
    }
}

/// To check if the user ID can access the device. Choose `only_owner` to check if the user is the
/// unit owner or one of unit members.
///
/// # Errors
///
/// Returns OK if the device is found or not. Otherwise errors will be returned.
pub async fn check_device(
    fn_name: &str,
    device_id: &str,
    user_id: &str,
    only_owner: bool, // to check if this `user_id` is the owner.
    roles: &HashMap<String, bool>,
    state: &AppState,
) -> Result<Option<Device>, ErrResp> {
    let cond = DeviceQueryCond {
        device_id: Some(device_id),
        ..Default::default()
    };
    let device = match state.model.device().get(&cond).await {
        Err(e) => {
            error!("[{}] get error: {}", fn_name, e);
            return Err(ErrResp::ErrDb(Some(e.to_string())));
        }
        Ok(device) => match device {
            None => return Ok(None),
            Some(device) => device,
        },
    };
    let unit_id = device.unit_id.as_str();
    match check_unit(fn_name, user_id, roles, unit_id, only_owner, state).await? {
        None => Ok(None),
        Some(_) => Ok(Some(device)),
    }
}

/// To generate a key for managing managers. Empty unit for public networks.
pub fn gen_mgr_key(unit: &str, name: &str) -> String {
    format!("{}.{}", unit, name)
}

/// To hide the credentials of the host URI in API responses. The broker uses the credentials to
/// connect to the message broker, and they may be the management account of RabbitMQ or the API
/// key of EMQX.
pub fn hide_host_uri_credentials(host_uri: &str) -> String {
    match Url::parse(host_uri) {
        Err(_) => "".to_string(),
        Ok(mut uri) => {
            let _ = uri.set_username("");
            let _ = uri.set_password(None);
            uri.to_string()
        }
    }
}

/// To use the current host URI if the new host URI has no credentials and other parts are the same
/// as the current host URI, because API responses hide the credentials.
///
/// The credentials are not used for other hosts or paths (virtual hosts), so that they will not be
/// sent to the hosts or used for the virtual hosts specified by users.
pub fn restore_host_uri_credentials(new_host_uri: &mut Option<String>, current_host_uri: &str) {
    let new_uri = match new_host_uri.as_ref() {
        None => return,
        Some(host_uri) => match Url::parse(host_uri.as_str()) {
            Err(_) => return,
            Ok(uri) => uri,
        },
    };
    if !new_uri.username().is_empty() || new_uri.password().is_some() {
        return;
    }
    if new_uri.as_str() == hide_host_uri_credentials(current_host_uri).as_str() {
        *new_host_uri = Some(current_host_uri.to_string());
    }
}
