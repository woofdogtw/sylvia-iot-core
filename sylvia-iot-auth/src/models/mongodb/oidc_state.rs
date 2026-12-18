use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use jiff::SignedDuration;
use mongodb::{
    Database,
    bson::{DateTime, doc},
};
use serde::{Deserialize, Serialize};

use super::super::oidc_state::{EXPIRES, OidcState, OidcStateModel};
use super::{from_bson_time, to_bson_time};

/// Model instance.
pub struct Model {
    /// The associated database connection.
    conn: Arc<Database>,
}

/// MongoDB schema.
#[derive(Deserialize, Serialize)]
struct Schema {
    #[serde(rename = "stateId")]
    state_id: String,
    #[serde(rename = "expiresAt")]
    expires_at: DateTime,
    provider: String,
    nonce: String,
    #[serde(rename = "codeVerifier")]
    code_verifier: String,
    #[serde(rename = "loginState")]
    login_state: String,
    #[serde(rename = "createdAt")]
    created_at: DateTime,
}

const COL_NAME: &'static str = "oidcState";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<Database>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl OidcStateModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let indexes = vec![
            doc! {"name": "stateId_1", "key": {"stateId": 1}, "unique": true},
            doc! {"name": "ttl_1", "key": {"createdAt": 1}, "expireAfterSeconds": EXPIRES + 60},
        ];
        let command = doc! {
            "createIndexes": COL_NAME,
            "indexes": indexes,
        };
        self.conn.run_command(command).await?;
        Ok(())
    }

    async fn get(&self, state_id: &str) -> Result<Option<OidcState>, Box<dyn StdError>> {
        let mut cursor = self
            .conn
            .collection::<Schema>(COL_NAME)
            .find(doc! {"stateId": state_id})
            .await?;
        if let Some(item) = cursor.try_next().await? {
            return Ok(Some(OidcState {
                state_id: item.state_id,
                expires_at: from_bson_time(&item.expires_at),
                provider: item.provider,
                nonce: item.nonce,
                code_verifier: item.code_verifier,
                login_state: item.login_state,
            }));
        }
        Ok(None)
    }

    async fn add(&self, state: &OidcState) -> Result<(), Box<dyn StdError>> {
        let item = Schema {
            state_id: state.state_id.clone(),
            expires_at: to_bson_time(&state.expires_at),
            provider: state.provider.clone(),
            nonce: state.nonce.clone(),
            code_verifier: state.code_verifier.clone(),
            login_state: state.login_state.clone(),
            created_at: to_bson_time(&(state.expires_at - SignedDuration::from_secs(EXPIRES))),
        };
        self.conn
            .collection::<Schema>(COL_NAME)
            .insert_one(item)
            .await?;
        Ok(())
    }

    async fn del(&self, state_id: &str) -> Result<(), Box<dyn StdError>> {
        self.conn
            .collection::<Schema>(COL_NAME)
            .delete_many(doc! {"stateId": state_id})
            .await?;
        Ok(())
    }
}
