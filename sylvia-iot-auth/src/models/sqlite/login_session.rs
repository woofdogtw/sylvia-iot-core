use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use jiff::Timestamp;
use sqlx::SqlitePool;

use super::{
    super::login_session::{LoginSession, LoginSessionModel, QueryCond},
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
    session_id: String,
    /// i64 as time tick from Epoch in milliseconds.
    expires_at: i64,
    user_id: String,
    client_id: String,
    redirect_uri: String,
}

const TABLE_NAME: &'static str = "login_session";
const FIELDS: &'static [&'static str] = &[
    "session_id",
    "expires_at",
    "user_id",
    "client_id",
    "redirect_uri",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS login_session (\
    session_id TEXT NOT NULL UNIQUE,\
    expires_at INTEGER NOT NULL,\
    user_id TEXT NOT NULL,\
    client_id TEXT NOT NULL,\
    redirect_uri TEXT NOT NULL,\
    PRIMARY KEY (session_id))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl LoginSessionModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let _ = sqlx::query(TABLE_INIT_SQL)
            .execute(self.conn.as_ref())
            .await?;
        Ok(())
    }

    async fn get(&self, session_id: &str) -> Result<Option<LoginSession>, Box<dyn StdError>> {
        let cond = QueryCond {
            session_id: Some(session_id),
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
        Ok(Some(LoginSession {
            session_id: row.session_id,
            expires_at: timestamp::from_millis(row.expires_at),
            user_id: row.user_id,
            client_id: row.client_id,
            redirect_uri: row.redirect_uri,
        }))
    }

    async fn add(&self, session: &LoginSession) -> Result<(), Box<dyn StdError>> {
        // SQLite has no TTL, so remove expired sessions here.
        let mut sql = Sql::delete(TABLE_NAME);
        sql.and_where()
            .push("expires_at<")
            .push_bind(Timestamp::now().as_millisecond());
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;

        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(session.session_id.as_str())
            .push_bind(session.expires_at.as_millisecond())
            .push_bind(session.user_id.as_str())
            .push_bind(session.client_id.as_str())
            .push_bind(session.redirect_uri.as_str())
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
    if let Some(value) = cond.session_id {
        sql.and_where().push("session_id=").push_bind(value);
    }
    if let Some(value) = cond.user_id {
        sql.and_where().push("user_id=").push_bind(value);
    }
}
