//! Client data maintenance.

use std::sync::Arc;

use tracing::{error, info};

use sylvia_iot_corelib::strings;

use crate::models::{
    Model,
    client::{self, Cursor as ClientCursor},
};

const LIST_CURSOR_MAX: u64 = 100;

/// Starts a task that replaces all legacy plaintext client secrets with their hashes.
pub fn spawn_hash_secrets(model: Arc<dyn Model>) {
    const FN_NAME: &'static str = "spawn_hash_secrets";

    tokio::spawn(async move {
        match hash_secrets(&model).await {
            Err(e) => error!("[{}] {}", FN_NAME, e),
            Ok(0) => (),
            Ok(count) => info!("[{}] hashed {} client secrets", FN_NAME, count),
        }
    });
}

/// Replaces the stored client secret with the hash of `secret`.
pub async fn rehash_secret(
    model: &Arc<dyn Model>,
    user_id: &str,
    client_id: &str,
    secret: &str,
) -> Result<(), String> {
    let cond = client::UpdateQueryCond { user_id, client_id };
    let updates = client::Updates {
        client_secret: Some(Some(strings::secret_hash(secret))),
        ..Default::default()
    };
    if let Err(e) = model.client().update(&cond, &updates).await {
        return Err(format!("update client secret error: {}", e));
    }
    Ok(())
}

/// Replaces all legacy plaintext client secrets with their hashes, one batch at a time. Returns
/// the number of the replaced secrets.
async fn hash_secrets(model: &Arc<dyn Model>) -> Result<u64, String> {
    let cond = client::ListQueryCond {
        ..Default::default()
    };
    let opts = client::ListOptions {
        cond: &cond,
        offset: None,
        limit: None,
        sort: None,
        cursor_max: Some(LIST_CURSOR_MAX),
    };
    let mut count = 0;
    let mut cursor: Option<Box<dyn ClientCursor>> = None;
    loop {
        let (list, next) = match model.client().list(&opts, cursor).await {
            Err(e) => return Err(format!("list client error: {}", e)),
            Ok(result) => result,
        };
        for c in list.iter() {
            if let Some(secret) = c.client_secret.as_ref() {
                if strings::secret_need_rehash(secret.as_str()) {
                    rehash_secret(
                        model,
                        c.user_id.as_str(),
                        c.client_id.as_str(),
                        secret.as_str(),
                    )
                    .await?;
                    count += 1;
                }
            }
        }
        match next {
            None => break,
            Some(next) => cursor = Some(next),
        }
    }
    Ok(count)
}
