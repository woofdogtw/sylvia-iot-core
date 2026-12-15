use std::{collections::HashMap, error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use serde_json;
use sqlx::SqlitePool;

use super::{
    super::user::{
        Cursor, ListOptions, ListQueryCond, QueryCond, SortKey, Updates, User, UserModel,
    },
    Sql,
};
use sylvia_iot_corelib::timestamp;

/// Model instance.
pub struct Model {
    /// The associated database connection.
    conn: Arc<SqlitePool>,
}

/// Cursor instance.
///
/// The SQLite implementation uses the original list options and the progress offset.
pub struct DbCursor {
    offset: u64,
}

/// SQLite schema.
#[derive(sqlx::FromRow)]
struct Schema {
    user_id: String,
    account: String,
    /// i64 as time tick from Epoch in milliseconds.
    created_at: i64,
    /// i64 as time tick from Epoch in milliseconds.
    modified_at: i64,
    /// i64 as time tick from Epoch in milliseconds.
    verified_at: Option<i64>,
    /// i64 as time tick from Epoch in milliseconds.
    expired_at: Option<i64>,
    /// i64 as time tick from Epoch in milliseconds.
    disabled_at: Option<i64>,
    /// JSON string value such as `{"role1":true,"role2":false}`.
    roles: String,
    password: String,
    salt: String,
    name: String,
    info: String,
}

/// Use "COUNT(*)" instead of "COUNT(fields...)" to simplify the implementation.
#[derive(sqlx::FromRow)]
struct CountSchema {
    #[sqlx(rename = "COUNT(*)")]
    count: i64,
}

const TABLE_NAME: &'static str = "user";
const FIELDS: &'static [&'static str] = &[
    "user_id",
    "account",
    "created_at",
    "modified_at",
    "verified_at",
    "expired_at",
    "disabled_at",
    "roles",
    "password",
    "salt",
    "name",
    "info",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS user (\
    user_id TEXT NOT NULL UNIQUE,\
    account TEXT NOT NULL UNIQUE,\
    created_at INTEGER NOT NULL,\
    modified_at INTEGER NOT NULL,\
    verified_at INTEGER,\
    expired_at INTEGER,\
    disabled_at INTEGER,\
    roles TEXT,\
    password TEXT NOT NULL,\
    salt TEXT NOT NULL,\
    name TEXT NOT NULL,\
    info TEXT,\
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
impl UserModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let _ = sqlx::query(TABLE_INIT_SQL)
            .execute(self.conn.as_ref())
            .await?;
        Ok(())
    }

    async fn count(&self, cond: &ListQueryCond) -> Result<u64, Box<dyn StdError>> {
        let mut sql = Sql::count(TABLE_NAME);
        build_list_where(&mut sql, cond);

        let result: Result<CountSchema, sqlx::Error> = sql
            .builder
            .build_query_as()
            .fetch_one(self.conn.as_ref())
            .await;

        let row = match result {
            Err(e) => {
                return Err(Box::new(e));
            }
            Ok(row) => row,
        };
        Ok(row.count as u64)
    }

    async fn list(
        &self,
        opts: &ListOptions,
        cursor: Option<Box<dyn Cursor>>,
    ) -> Result<(Vec<User>, Option<Box<dyn Cursor>>), Box<dyn StdError>> {
        let mut cursor = match cursor {
            None => Box::new(DbCursor::new()),
            Some(cursor) => cursor,
        };

        let mut opts = ListOptions { ..*opts };
        if let Some(offset) = opts.offset {
            opts.offset = Some(offset + cursor.offset());
        } else {
            opts.offset = Some(cursor.offset());
        }
        let opts_limit = opts.limit;
        if let Some(limit) = opts_limit {
            if limit > 0 {
                if cursor.offset() >= limit {
                    return Ok((vec![], None));
                }
                opts.limit = Some(limit - cursor.offset());
            }
        }
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        build_list_where(&mut sql, opts.cond);
        build_sort(&mut sql, &opts);
        sql.limit_offset(opts.limit, opts.offset.unwrap_or(0));

        let mut rows = sql
            .builder
            .build_query_as::<Schema>()
            .fetch(self.conn.as_ref());

        let mut count: u64 = 0;
        let mut list = vec![];
        while let Some(row) = rows.try_next().await? {
            let _ = cursor.as_mut().try_next().await?;
            let roles: HashMap<String, bool> = match serde_json::from_str(row.roles.as_str()) {
                Err(_) => HashMap::new(),
                Ok(roles) => roles,
            };
            list.push(User {
                user_id: row.user_id,
                account: row.account,
                created_at: timestamp::from_millis(row.created_at),
                modified_at: timestamp::from_millis(row.modified_at),
                verified_at: match row.verified_at {
                    None => None,
                    Some(value) => Some(timestamp::from_millis(value)),
                },
                expired_at: match row.expired_at {
                    None => None,
                    Some(value) => Some(timestamp::from_millis(value)),
                },
                disabled_at: match row.disabled_at {
                    None => None,
                    Some(value) => Some(timestamp::from_millis(value)),
                },
                roles,
                password: row.password,
                salt: row.salt,
                name: row.name,
                info: serde_json::from_str(row.info.as_str())?,
            });
            if let Some(limit) = opts_limit {
                if limit > 0 && cursor.offset() >= limit {
                    if let Some(cursor_max) = opts.cursor_max {
                        if (count + 1) >= cursor_max {
                            return Ok((list, Some(cursor)));
                        }
                    }
                    return Ok((list, None));
                }
            }
            if let Some(cursor_max) = opts.cursor_max {
                count += 1;
                if count >= cursor_max {
                    return Ok((list, Some(cursor)));
                }
            }
        }
        Ok((list, None))
    }

    async fn get(&self, cond: &QueryCond) -> Result<Option<User>, Box<dyn StdError>> {
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        build_where(&mut sql, cond);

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

        let roles: HashMap<String, bool> = match serde_json::from_str(row.roles.as_str()) {
            Err(_) => HashMap::new(),
            Ok(roles) => roles,
        };
        Ok(Some(User {
            user_id: row.user_id,
            account: row.account,
            created_at: timestamp::from_millis(row.created_at),
            modified_at: timestamp::from_millis(row.modified_at),
            verified_at: match row.verified_at {
                None => None,
                Some(value) => Some(timestamp::from_millis(value)),
            },
            expired_at: match row.expired_at {
                None => None,
                Some(value) => Some(timestamp::from_millis(value)),
            },
            disabled_at: match row.disabled_at {
                None => None,
                Some(value) => Some(timestamp::from_millis(value)),
            },
            roles,
            password: row.password,
            salt: row.salt,
            name: row.name,
            info: serde_json::from_str(row.info.as_str())?,
        }))
    }

    async fn add(&self, user: &User) -> Result<(), Box<dyn StdError>> {
        let roles = match serde_json::to_string(&user.roles) {
            Err(_) => "{}".to_string(),
            Ok(value) => value,
        };
        let info = match serde_json::to_string(&user.info) {
            Err(_) => "{}".to_string(),
            Ok(value) => value,
        };
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(user.user_id.as_str())
            .push_bind(user.account.to_lowercase().as_str())
            .push_bind(user.created_at.as_millisecond())
            .push_bind(user.modified_at.as_millisecond())
            .push_bind(user.verified_at.map(|value| value.as_millisecond()))
            .push_bind(user.expired_at.map(|value| value.as_millisecond()))
            .push_bind(user.disabled_at.map(|value| value.as_millisecond()))
            .push_bind(roles)
            .push_bind(user.password.as_str())
            .push_bind(user.salt.as_str())
            .push_bind(user.name.as_str())
            .push_bind(info)
            .push_unseparated(")");
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn del(&self, user_id: &str) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::delete(TABLE_NAME);
        sql.and_where().push("user_id=").push_bind(user_id);
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn update(&self, user_id: &str, updates: &Updates) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::update(TABLE_NAME);
        if !build_update_where(&mut sql, user_id, updates) {
            return Ok(());
        }
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }
}

impl DbCursor {
    /// To create the cursor instance.
    pub fn new() -> Self {
        DbCursor { offset: 0 }
    }
}

#[async_trait]
impl Cursor for DbCursor {
    async fn try_next(&mut self) -> Result<Option<User>, Box<dyn StdError>> {
        self.offset += 1;
        Ok(None)
    }

    fn offset(&self) -> u64 {
        self.offset
    }
}

/// Transforms query conditions to the SQL builder.
fn build_where(sql: &mut Sql, cond: &QueryCond) {
    if let Some(value) = cond.user_id {
        sql.and_where().push("user_id=").push_bind(value);
    }
    if let Some(value) = cond.account {
        sql.and_where()
            .push("account=")
            .push_bind(value.to_lowercase().as_str());
    }
}

/// Transforms query conditions to the SQL builder.
fn build_list_where(sql: &mut Sql, cond: &ListQueryCond) {
    if let Some(value) = cond.user_id {
        sql.and_where().push("user_id=").push_bind(value);
    }
    if let Some(value) = cond.account {
        sql.and_where()
            .push("account=")
            .push_bind(value.to_lowercase().as_str());
    }
    if let Some(value) = cond.account_contains {
        sql.and_where_like("account", value.to_lowercase().as_str());
    }
    if let Some(value) = cond.verified_at {
        if value {
            sql.and_where().push("verified_at IS NOT NULL");
        } else {
            sql.and_where().push("verified_at IS NULL");
        }
    }
    if let Some(value) = cond.disabled_at {
        if value {
            sql.and_where().push("disabled_at IS NOT NULL");
        } else {
            sql.and_where().push("disabled_at IS NULL");
        }
    }
    if let Some(value) = cond.expired_before.as_ref() {
        sql.and_where()
            .push("expired_at<")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.name_contains {
        sql.and_where_like("name", value);
    }
}

/// Transforms model options to the SQL builder.
fn build_sort(sql: &mut Sql, opts: &ListOptions) {
    if let Some(sort_cond) = opts.sort.as_ref() {
        for cond in sort_cond.iter() {
            let key = match cond.key {
                SortKey::Account => "account",
                SortKey::CreatedAt => "created_at",
                SortKey::ModifiedAt => "modified_at",
                SortKey::VerifiedAt => "verified_at",
                SortKey::ExpiredAt => "expired_at",
                SortKey::DisabledAt => "disabled_at",
                SortKey::Name => "name",
            };
            sql.order_by(key, cond.asc);
        }
    }
}

/// Transforms query conditions and the model object to the SQL builder.
fn build_update_where(sql: &mut Sql, user_id: &str, updates: &Updates) -> bool {
    let mut count = 0;
    if let Some(value) = updates.modified_at.as_ref() {
        sql.set("modified_at").push_bind(value.as_millisecond());
        count += 1;
    }
    if let Some(value) = updates.verified_at.as_ref() {
        sql.set("verified_at").push_bind(value.as_millisecond());
        count += 1;
    }
    if let Some(value) = updates.expired_at.as_ref() {
        sql.set("expired_at")
            .push_bind(value.map(|value| value.as_millisecond()));
        count += 1;
    }
    if let Some(value) = updates.disabled_at.as_ref() {
        sql.set("disabled_at")
            .push_bind(value.map(|value| value.as_millisecond()));
        count += 1;
    }
    if let Some(value) = updates.roles {
        sql.set("roles")
            .push_bind(match serde_json::to_string(value) {
                Err(_) => "{}".to_string(),
                Ok(value) => value,
            });
        count += 1;
    }
    if let Some(value) = updates.password.as_ref() {
        sql.set("password").push_bind(value);
        count += 1;
    }
    if let Some(value) = updates.salt.as_ref() {
        sql.set("salt").push_bind(value);
        count += 1;
    }
    if let Some(value) = updates.name {
        sql.set("name").push_bind(value);
        count += 1;
    }
    if let Some(value) = updates.info {
        match serde_json::to_string(value) {
            Err(_) => {
                sql.set("info").push_bind("{}");
            }
            Ok(value) => {
                sql.set("info").push_bind(value);
            }
        }
        count += 1;
    }
    if count == 0 {
        return false;
    }

    sql.and_where().push("user_id=").push_bind(user_id);
    true
}
