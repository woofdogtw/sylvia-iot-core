use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use jiff::Timestamp;
use sqlx::SqlitePool;

use super::{
    super::oidc_state::{OidcState, OidcStateModel},
    Sql,
};
use sylvia_iot_corelib::timestamp;

/// Model instance.
pub struct Model {
    /// The associated database connection.
    conn: Arc<SqlitePool>,
}

/// SQLite schema.
#[derive(sqlx::FromRow)]
struct Schema {
    state_id: String,
    /// i64 as time tick from Epoch in milliseconds.
    expires_at: i64,
    provider: String,
    nonce: String,
    code_verifier: String,
    login_state: String,
}

const TABLE_NAME: &'static str = "oidc_state";
const FIELDS: &'static [&'static str] = &[
    "state_id",
    "expires_at",
    "provider",
    "nonce",
    "code_verifier",
    "login_state",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS oidc_state (\
    state_id TEXT NOT NULL UNIQUE,\
    expires_at INTEGER NOT NULL,\
    provider TEXT NOT NULL,\
    nonce TEXT NOT NULL,\
    code_verifier TEXT NOT NULL,\
    login_state TEXT NOT NULL,\
    PRIMARY KEY (state_id))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl OidcStateModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let _ = sqlx::query(TABLE_INIT_SQL)
            .execute(self.conn.as_ref())
            .await?;
        Ok(())
    }

    async fn get(&self, state_id: &str) -> Result<Option<OidcState>, Box<dyn StdError>> {
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        sql.and_where().push("state_id=").push_bind(state_id);

        let result: Result<Schema, sqlx::Error> = sql
            .builder
            .build_query_as()
            .fetch_one(self.conn.as_ref())
            .await;

        let row = match result {
            Err(e) => match e {
                sqlx::Error::RowNotFound => return Ok(None),
                _ => return Err(Box::new(e)),
            },
            Ok(row) => row,
        };
        Ok(Some(OidcState {
            state_id: row.state_id,
            expires_at: timestamp::from_millis(row.expires_at),
            provider: row.provider,
            nonce: row.nonce,
            code_verifier: row.code_verifier,
            login_state: row.login_state,
        }))
    }

    async fn add(&self, state: &OidcState) -> Result<(), Box<dyn StdError>> {
        // SQLite has no TTL, so remove expired states here.
        let mut sql = Sql::delete(TABLE_NAME);
        sql.and_where()
            .push("expires_at<")
            .push_bind(Timestamp::now().as_millisecond());
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;

        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(state.state_id.as_str())
            .push_bind(state.expires_at.as_millisecond())
            .push_bind(state.provider.as_str())
            .push_bind(state.nonce.as_str())
            .push_bind(state.code_verifier.as_str())
            .push_bind(state.login_state.as_str())
            .push_unseparated(")");
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn del(&self, state_id: &str) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::delete(TABLE_NAME);
        sql.and_where().push("state_id=").push_bind(state_id);
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }
}
