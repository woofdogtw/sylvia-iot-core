use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use jiff::Timestamp;
use sqlx::SqlitePool;

use super::{
    super::unit_invite::{QueryCond, UnitInvite, UnitInviteModel},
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
    invite_id: String,
    unit_id: String,
    code_hash: String,
    /// i64 as time tick from Epoch in milliseconds.
    created_at: i64,
    /// i64 as time tick from Epoch in milliseconds.
    expired_at: i64,
    created_by: String,
    max_uses: i64,
    remaining_uses: i64,
}

const TABLE_NAME: &'static str = "unit_invite";
const FIELDS: &'static [&'static str] = &[
    "invite_id",
    "unit_id",
    "code_hash",
    "created_at",
    "expired_at",
    "created_by",
    "max_uses",
    "remaining_uses",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS unit_invite (\
    invite_id TEXT NOT NULL UNIQUE,\
    unit_id TEXT NOT NULL,\
    code_hash TEXT NOT NULL UNIQUE,\
    created_at INTEGER NOT NULL,\
    expired_at INTEGER NOT NULL,\
    created_by TEXT NOT NULL,\
    max_uses INTEGER NOT NULL,\
    remaining_uses INTEGER NOT NULL,\
    PRIMARY KEY (invite_id))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl UnitInviteModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let _ = sqlx::query(TABLE_INIT_SQL)
            .execute(self.conn.as_ref())
            .await?;
        Ok(())
    }

    async fn list(&self, unit_id: &str) -> Result<Vec<UnitInvite>, Box<dyn StdError>> {
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        sql.and_where().push("unit_id=").push_bind(unit_id);
        sql.order_by("created_at", true);
        let rows: Vec<Schema> = sql
            .builder
            .build_query_as()
            .fetch_all(self.conn.as_ref())
            .await?;
        Ok(rows.into_iter().map(to_invite).collect())
    }

    async fn get(&self, cond: &QueryCond) -> Result<Option<UnitInvite>, Box<dyn StdError>> {
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        build_where(&mut sql, cond);

        let result: Result<Schema, sqlx::Error> = sql
            .builder
            .build_query_as()
            .fetch_one(self.conn.as_ref())
            .await;
        match result {
            Err(sqlx::Error::RowNotFound) => Ok(None),
            Err(e) => Err(Box::new(e)),
            Ok(row) => Ok(Some(to_invite(row))),
        }
    }

    async fn add(&self, invite: &UnitInvite) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(invite.invite_id.as_str())
            .push_bind(invite.unit_id.as_str())
            .push_bind(invite.code_hash.as_str())
            .push_bind(invite.created_at.as_millisecond())
            .push_bind(invite.expired_at.as_millisecond())
            .push_bind(invite.created_by.as_str())
            .push_bind(invite.max_uses as i64)
            .push_bind(invite.remaining_uses as i64)
            .push_unseparated(")");
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn del(&self, cond: &QueryCond) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::delete(TABLE_NAME);
        build_where(&mut sql, cond);
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn use_once(&self, invite_id: &str, now: Timestamp) -> Result<bool, Box<dyn StdError>> {
        let mut sql = Sql::update(TABLE_NAME);
        sql.set("remaining_uses").push("remaining_uses-1");
        sql.and_where().push("invite_id=").push_bind(invite_id);
        sql.and_where().push("remaining_uses>0");
        sql.and_where()
            .push("expired_at>")
            .push_bind(now.as_millisecond());
        let result = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(result.rows_affected() > 0)
    }
}

/// Transforms query conditions to the SQL builder.
fn build_where(sql: &mut Sql, cond: &QueryCond) {
    if let Some(value) = cond.invite_id {
        sql.and_where().push("invite_id=").push_bind(value);
    }
    if let Some(value) = cond.unit_id {
        sql.and_where().push("unit_id=").push_bind(value);
    }
    if let Some(value) = cond.code_hash {
        sql.and_where().push("code_hash=").push_bind(value);
    }
    if let Some(value) = cond.expired_before {
        sql.and_where()
            .push("expired_at<")
            .push_bind(value.as_millisecond());
    }
}

fn to_invite(row: Schema) -> UnitInvite {
    UnitInvite {
        invite_id: row.invite_id,
        unit_id: row.unit_id,
        code_hash: row.code_hash,
        created_at: timestamp::from_millis(row.created_at),
        expired_at: timestamp::from_millis(row.expired_at),
        created_by: row.created_by,
        max_uses: row.max_uses as u64,
        remaining_uses: row.remaining_uses as u64,
    }
}
