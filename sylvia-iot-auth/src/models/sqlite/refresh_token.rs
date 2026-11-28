use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use sqlx::SqlitePool;

use super::{
    super::refresh_token::{QueryCond, RefreshToken, RefreshTokenModel},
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
    refresh_token: String,
    /// i64 as time tick from Epoch in milliseconds.
    expires_at: i64,
    scope: Option<String>,
    client_id: String,
    redirect_uri: String,
    user_id: String,
}

const TABLE_NAME: &'static str = "refresh_token";
const FIELDS: &'static [&'static str] = &[
    "refresh_token",
    "expires_at",
    "scope",
    "client_id",
    "redirect_uri",
    "user_id",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS refresh_token (\
    refresh_token TEXT NOT NULL UNIQUE,\
    expires_at INTEGER NOT NULL,\
    scope TEXT,\
    client_id TEXT NOT NULL,\
    redirect_uri TEXT NOT NULL,\
    user_id TEXT NOT NULL,\
    PRIMARY KEY (refresh_token))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl RefreshTokenModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let _ = sqlx::query(TABLE_INIT_SQL)
            .execute(self.conn.as_ref())
            .await?;
        Ok(())
    }

    async fn get(&self, refresh_token: &str) -> Result<Option<RefreshToken>, Box<dyn StdError>> {
        let cond = QueryCond {
            refresh_token: Some(refresh_token),
            ..Default::default()
        };
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        get_query_sql(&mut sql, &cond);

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
        Ok(Some(RefreshToken {
            refresh_token: row.refresh_token,
            expires_at: timestamp::from_millis(row.expires_at),
            scope: row.scope,
            client_id: row.client_id,
            user_id: row.user_id,
            redirect_uri: row.redirect_uri,
        }))
    }

    async fn add(&self, token: &RefreshToken) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(token.refresh_token.as_str())
            .push_bind(token.expires_at.as_millisecond())
            .push_bind(token.scope.as_deref())
            .push_bind(token.client_id.as_str())
            .push_bind(token.redirect_uri.as_str())
            .push_bind(token.user_id.as_str())
            .push_unseparated(")");
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn del(&self, cond: &QueryCond) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::delete(TABLE_NAME);
        get_query_sql(&mut sql, cond);
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }
}

/// Transforms query conditions to the SQL builder.
fn get_query_sql(sql: &mut Sql, cond: &QueryCond) {
    if let Some(value) = cond.refresh_token {
        sql.and_where().push("refresh_token=").push_bind(value);
    }
    if let Some(value) = cond.client_id {
        sql.and_where().push("client_id=").push_bind(value);
    }
    if let Some(value) = cond.user_id {
        sql.and_where().push("user_id=").push_bind(value);
    }
}
