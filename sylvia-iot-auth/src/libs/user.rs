//! User data maintenance.

use std::{sync::Arc, time::Duration};

use jiff::{SignedDuration, Timestamp};
use tokio::time;
use tracing::{error, info};

use crate::models::{
    Model, access_token, authorization_code,
    client::{self, Cursor as ClientCursor},
    login_session, refresh_token,
    user::{self, Cursor as UserCursor},
};

const LIST_CURSOR_MAX: u64 = 100;

/// Deletes the user and all data of the user: clients (with their tokens), authorization codes,
/// access tokens, refresh tokens and login sessions. The user is deleted last so that a failed
/// deletion can be retried.
pub async fn del_user(model: &Arc<dyn Model>, user_id: &str) -> Result<(), String> {
    del_clients(model, user_id).await?;
    del_tokens(model, Some(user_id), None).await?;
    let cond = login_session::QueryCond {
        user_id: Some(user_id),
        ..Default::default()
    };
    if let Err(e) = model.login_session().del(&cond).await {
        return Err(format!("delete login session error: {}", e));
    }
    if let Err(e) = model.user().del(user_id).await {
        return Err(format!("delete user error: {}", e));
    }
    Ok(())
}

/// Deletes all clients of the user and the tokens issued by these clients.
pub async fn del_clients(model: &Arc<dyn Model>, user_id: &str) -> Result<(), String> {
    let mut client_ids = vec![];
    let cond = client::ListQueryCond {
        user_id: Some(user_id),
        ..Default::default()
    };
    let opts = client::ListOptions {
        cond: &cond,
        offset: None,
        limit: None,
        sort: None,
        cursor_max: Some(LIST_CURSOR_MAX),
    };
    let mut cursor: Option<Box<dyn ClientCursor>> = None;
    loop {
        let (list, next) = match model.client().list(&opts, cursor).await {
            Err(e) => return Err(format!("list client error: {}", e)),
            Ok(result) => result,
        };
        client_ids.extend(list.into_iter().map(|c| c.client_id));
        match next {
            None => break,
            Some(next) => cursor = Some(next),
        }
    }
    for client_id in client_ids.iter() {
        del_tokens(model, None, Some(client_id.as_str())).await?;
    }
    let cond = client::QueryCond {
        user_id: Some(user_id),
        ..Default::default()
    };
    if let Err(e) = model.client().del(&cond).await {
        return Err(format!("delete client error: {}", e));
    }
    Ok(())
}

/// Starts a task that deletes unverified users whose `expired_at` is older than `retention`, every
/// `interval`.
pub fn spawn_cleanup(model: Arc<dyn Model>, retention: Duration, interval: Duration) {
    tokio::spawn(async move {
        let mut timer = time::interval(interval);
        timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            cleanup(&model, retention).await;
        }
    });
}

async fn cleanup(model: &Arc<dyn Model>, retention: Duration) {
    const FN_NAME: &'static str = "cleanup";

    let retention = SignedDuration::try_from(retention).unwrap_or(SignedDuration::MAX);
    let deadline = Timestamp::now()
        .checked_sub(retention)
        .unwrap_or(Timestamp::MIN);
    let mut user_ids = vec![];
    let cond = user::ListQueryCond {
        verified_at: Some(false),
        ..Default::default()
    };
    let opts = user::ListOptions {
        cond: &cond,
        offset: None,
        limit: None,
        sort: None,
        cursor_max: Some(LIST_CURSOR_MAX),
    };
    let mut cursor: Option<Box<dyn UserCursor>> = None;
    loop {
        let (list, next) = match model.user().list(&opts, cursor).await {
            Err(e) => {
                error!("[{}] list user error: {}", FN_NAME, e);
                return;
            }
            Ok(result) => result,
        };
        user_ids.extend(
            list.into_iter()
                .filter(|u| u.expired_at.is_some_and(|t| t < deadline))
                .map(|u| u.user_id),
        );
        match next {
            None => break,
            Some(next) => cursor = Some(next),
        }
    }
    for user_id in user_ids.iter() {
        match del_user(model, user_id.as_str()).await {
            Err(e) => error!("[{}] delete user {} error: {}", FN_NAME, user_id, e),
            Ok(_) => info!("[{}] deleted unverified user {}", FN_NAME, user_id),
        }
    }
}

async fn del_tokens(
    model: &Arc<dyn Model>,
    user_id: Option<&str>,
    client_id: Option<&str>,
) -> Result<(), String> {
    let cond = authorization_code::QueryCond {
        user_id,
        client_id,
        ..Default::default()
    };
    if let Err(e) = model.authorization_code().del(&cond).await {
        return Err(format!("delete authorization code error: {}", e));
    }
    let cond = access_token::QueryCond {
        user_id,
        client_id,
        ..Default::default()
    };
    if let Err(e) = model.access_token().del(&cond).await {
        return Err(format!("delete access token error: {}", e));
    }
    let cond = refresh_token::QueryCond {
        user_id,
        client_id,
        ..Default::default()
    };
    if let Err(e) = model.refresh_token().del(&cond).await {
        return Err(format!("delete refresh token error: {}", e));
    }
    Ok(())
}
