use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use sqlx::SqlitePool;

use super::{
    super::member::{Member, MemberModel},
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
    user_id: String,
    account: String,
    name: String,
    /// i64 as time tick from Epoch in milliseconds.
    modified_at: i64,
}

const TABLE_NAME: &'static str = "member";
const FIELDS: &'static [&'static str] = &["user_id", "account", "name", "modified_at"];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS member (\
    user_id TEXT NOT NULL UNIQUE,\
    account TEXT NOT NULL,\
    name TEXT NOT NULL,\
    modified_at INTEGER NOT NULL,\
    PRIMARY KEY (user_id))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl MemberModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let _ = sqlx::query(TABLE_INIT_SQL)
            .execute(self.conn.as_ref())
            .await?;
        Ok(())
    }

    async fn list(&self, user_ids: &[String]) -> Result<Vec<Member>, Box<dyn StdError>> {
        if user_ids.len() == 0 {
            return Ok(vec![]);
        }
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        sql.and_where().push("user_id IN (");
        let mut separated = sql.builder.separated(",");
        for user_id in user_ids.iter() {
            separated.push_bind(user_id.as_str());
        }
        separated.push_unseparated(")");
        let rows: Vec<Schema> = sql
            .builder
            .build_query_as()
            .fetch_all(self.conn.as_ref())
            .await?;
        Ok(rows.into_iter().map(to_member).collect())
    }

    async fn get(&self, user_id: &str) -> Result<Option<Member>, Box<dyn StdError>> {
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        sql.and_where().push("user_id=").push_bind(user_id);

        let result: Result<Schema, sqlx::Error> = sql
            .builder
            .build_query_as()
            .fetch_one(self.conn.as_ref())
            .await;
        match result {
            Err(sqlx::Error::RowNotFound) => Ok(None),
            Err(e) => Err(Box::new(e)),
            Ok(row) => Ok(Some(to_member(row))),
        }
    }

    async fn upsert(&self, member: &Member) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(member.user_id.as_str())
            .push_bind(member.account.as_str())
            .push_bind(member.name.as_str())
            .push_bind(member.modified_at.as_millisecond())
            .push_unseparated(")");
        sql.builder.push(
            " ON CONFLICT(user_id) DO UPDATE SET account=excluded.account,name=excluded.name,\
             modified_at=excluded.modified_at",
        );
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn del(&self, user_id: &str) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::delete(TABLE_NAME);
        sql.and_where().push("user_id=").push_bind(user_id);
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }
}

fn to_member(row: Schema) -> Member {
    Member {
        user_id: row.user_id,
        account: row.account,
        name: row.name,
        modified_at: timestamp::from_millis(row.modified_at),
    }
}
