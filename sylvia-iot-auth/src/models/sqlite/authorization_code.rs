use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use sqlx::SqlitePool;

use super::{
    super::authorization_code::{AuthorizationCode, AuthorizationCodeModel, QueryCond},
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
    code: String,
    /// i64 as time tick from Epoch in milliseconds.
    expires_at: i64,
    redirect_uri: String,
    scope: Option<String>,
    client_id: String,
    user_id: String,
    pkce: Option<String>,
}

const TABLE_NAME: &'static str = "authorization_code";
const FIELDS: &'static [&'static str] = &[
    "code",
    "expires_at",
    "redirect_uri",
    "scope",
    "client_id",
    "user_id",
    "pkce",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS authorization_code (\
    code TEXT NOT NULL UNIQUE,\
    expires_at INTEGER NOT NULL,\
    redirect_uri TEXT NOT NULL,\
    scope TEXT,\
    client_id TEXT NOT NULL,\
    user_id TEXT NOT NULL,\
    pkce TEXT,\
    PRIMARY KEY (code))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl AuthorizationCodeModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let _ = sqlx::query(TABLE_INIT_SQL)
            .execute(self.conn.as_ref())
            .await?;
        Ok(())
    }

    async fn get(&self, code: &str) -> Result<Option<AuthorizationCode>, Box<dyn StdError>> {
        let cond = QueryCond {
            code: Some(code),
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
        Ok(Some(AuthorizationCode {
            code: row.code,
            expires_at: timestamp::from_millis(row.expires_at),
            redirect_uri: row.redirect_uri,
            scope: row.scope,
            client_id: row.client_id,
            user_id: row.user_id,
            pkce: row.pkce,
        }))
    }

    async fn add(&self, code: &AuthorizationCode) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(code.code.as_str())
            .push_bind(code.expires_at.as_millisecond())
            .push_bind(code.redirect_uri.as_str())
            .push_bind(code.scope.as_deref())
            .push_bind(code.client_id.as_str())
            .push_bind(code.user_id.as_str())
            .push_bind(code.pkce.as_deref())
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
    if let Some(value) = cond.code {
        sql.and_where().push("code=").push_bind(value);
    }
    if let Some(value) = cond.client_id {
        sql.and_where().push("client_id=").push_bind(value);
    }
    if let Some(value) = cond.user_id {
        sql.and_where().push("user_id=").push_bind(value);
    }
}
