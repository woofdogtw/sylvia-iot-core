use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use sqlx::SqlitePool;

use super::{
    super::user_identity::{QueryCond, UserIdentity, UserIdentityModel},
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
    provider: String,
    subject: String,
    user_id: String,
    email: String,
    /// i64 as time tick from Epoch in milliseconds.
    created_at: i64,
}

const TABLE_NAME: &'static str = "user_identity";
const FIELDS: &'static [&'static str] = &["provider", "subject", "user_id", "email", "created_at"];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS user_identity (\
    provider TEXT NOT NULL,\
    subject TEXT NOT NULL,\
    user_id TEXT NOT NULL,\
    email TEXT NOT NULL,\
    created_at INTEGER NOT NULL,\
    UNIQUE (user_id,provider),\
    PRIMARY KEY (provider,subject))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl UserIdentityModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let _ = sqlx::query(TABLE_INIT_SQL)
            .execute(self.conn.as_ref())
            .await?;
        Ok(())
    }

    async fn list(&self, cond: &QueryCond) -> Result<Vec<UserIdentity>, Box<dyn StdError>> {
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        get_query_sql(&mut sql, cond);
        sql.order_by("provider", true);

        let rows: Vec<Schema> = sql
            .builder
            .build_query_as()
            .fetch_all(self.conn.as_ref())
            .await?;
        Ok(rows.into_iter().map(to_identity).collect())
    }

    async fn get(
        &self,
        provider: &str,
        subject: &str,
    ) -> Result<Option<UserIdentity>, Box<dyn StdError>> {
        let cond = QueryCond {
            provider: Some(provider),
            subject: Some(subject),
            ..Default::default()
        };
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        get_query_sql(&mut sql, &cond);

        let result: Result<Schema, sqlx::Error> = sql
            .builder
            .build_query_as()
            .fetch_one(self.conn.as_ref())
            .await;
        match result {
            Err(sqlx::Error::RowNotFound) => Ok(None),
            Err(e) => Err(Box::new(e)),
            Ok(row) => Ok(Some(to_identity(row))),
        }
    }

    async fn add(&self, identity: &UserIdentity) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(identity.provider.as_str())
            .push_bind(identity.subject.as_str())
            .push_bind(identity.user_id.as_str())
            .push_bind(identity.email.as_str())
            .push_bind(identity.created_at.as_millisecond())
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
    if let Some(value) = cond.provider {
        sql.and_where().push("provider=").push_bind(value);
    }
    if let Some(value) = cond.subject {
        sql.and_where().push("subject=").push_bind(value);
    }
    if let Some(value) = cond.user_id {
        sql.and_where().push("user_id=").push_bind(value);
    }
}

/// Transforms the row to the item.
fn to_identity(row: Schema) -> UserIdentity {
    UserIdentity {
        provider: row.provider,
        subject: row.subject,
        user_id: row.user_id,
        email: row.email,
        created_at: timestamp::from_millis(row.created_at),
    }
}
