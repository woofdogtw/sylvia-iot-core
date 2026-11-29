use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use jiff::Timestamp;
use sqlx::SqlitePool;

use super::{
    super::unit::{
        Cursor, ListOptions, ListQueryCond, QueryCond, SortKey, Unit, UnitModel, UpdateQueryCond,
        Updates,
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
    unit_id: String,
    code: String,
    /// i64 as time tick from Epoch in milliseconds.
    created_at: i64,
    /// i64 as time tick from Epoch in milliseconds.
    modified_at: i64,
    owner_id: String,
    /// Space-separated value such as `member_id1 member_id2`.
    member_ids: String,
    name: String,
    info: String,
}

/// Use "COUNT(*)" instead of "COUNT(fields...)" to simplify the implementation.
#[derive(sqlx::FromRow)]
struct CountSchema {
    #[sqlx(rename = "COUNT(*)")]
    count: i64,
}

const TABLE_NAME: &'static str = "unit";
const FIELDS: &'static [&'static str] = &[
    "unit_id",
    "code",
    "created_at",
    "modified_at",
    "owner_id",
    "member_ids",
    "name",
    "info",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS unit (\
    unit_id TEXT NOT NULL UNIQUE,\
    code TEXT NOT NULL UNIQUE,\
    created_at INTEGER NOT NULL,\
    modified_at INTEGER NOT NULL,\
    owner_id TEXT NOT NULL,\
    member_ids TEXT NOT NULL,\
    name TEXT NOT NULL,\
    info TEXT,\
    PRIMARY KEY (unit_id))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl UnitModel for Model {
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
            Err(e) => return Err(Box::new(e)),
            Ok(row) => row,
        };
        Ok(row.count as u64)
    }

    async fn list(
        &self,
        opts: &ListOptions,
        cursor: Option<Box<dyn Cursor>>,
    ) -> Result<(Vec<Unit>, Option<Box<dyn Cursor>>), Box<dyn StdError>> {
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
            let member_ids = row
                .member_ids
                .split(" ")
                .filter_map(|x| {
                    if x.len() > 0 {
                        Some(x.to_string())
                    } else {
                        None
                    }
                })
                .collect();
            list.push(Unit {
                unit_id: row.unit_id,
                code: row.code,
                created_at: timestamp::from_millis(row.created_at),
                modified_at: timestamp::from_millis(row.modified_at),
                owner_id: row.owner_id,
                member_ids,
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

    async fn get(&self, cond: &QueryCond) -> Result<Option<Unit>, Box<dyn StdError>> {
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

        let member_ids = row
            .member_ids
            .split(" ")
            .filter_map(|x| {
                if x.len() > 0 {
                    Some(x.to_string())
                } else {
                    None
                }
            })
            .collect();
        Ok(Some(Unit {
            unit_id: row.unit_id,
            code: row.code,
            created_at: timestamp::from_millis(row.created_at),
            modified_at: timestamp::from_millis(row.modified_at),
            owner_id: row.owner_id,
            member_ids,
            name: row.name,
            info: serde_json::from_str(row.info.as_str())?,
        }))
    }

    async fn add(&self, unit: &Unit) -> Result<(), Box<dyn StdError>> {
        let info = match serde_json::to_string(&unit.info) {
            Err(_) => "{}".to_string(),
            Ok(value) => value,
        };
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(unit.unit_id.as_str())
            .push_bind(unit.code.as_str())
            .push_bind(unit.created_at.as_millisecond())
            .push_bind(unit.modified_at.as_millisecond())
            .push_bind(unit.owner_id.as_str())
            .push_bind(unit.member_ids.join(" "))
            .push_bind(unit.name.as_str())
            .push_bind(info)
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

    async fn update(
        &self,
        cond: &UpdateQueryCond,
        updates: &Updates,
    ) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::update(TABLE_NAME);
        if !build_update_where(&mut sql, cond, updates) {
            return Ok(());
        }
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn add_member(
        &self,
        unit_id: &str,
        user_id: &str,
        modified_at: Timestamp,
    ) -> Result<bool, Box<dyn StdError>> {
        let mut sql = Sql::update(TABLE_NAME);
        sql.set("member_ids")
            .push("member_ids||' '||")
            .push_bind(user_id);
        sql.set("modified_at")
            .push_bind(modified_at.as_millisecond());
        sql.and_where().push("unit_id=").push_bind(unit_id);
        sql.and_where()
            .push("instr(' '||member_ids||' ',' '||")
            .push_bind(user_id)
            .push("||' ')=0");
        let result = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(result.rows_affected() > 0)
    }

    async fn del_member(
        &self,
        unit_id: Option<&str>,
        user_id: &str,
        modified_at: Timestamp,
    ) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::update(TABLE_NAME);
        sql.set("member_ids")
            .push("trim(replace(' '||member_ids||' ',' '||")
            .push_bind(user_id)
            .push("||' ',' '))");
        sql.set("modified_at")
            .push_bind(modified_at.as_millisecond());
        if let Some(unit_id) = unit_id {
            sql.and_where().push("unit_id=").push_bind(unit_id);
        }
        sql.and_where().push("owner_id<>").push_bind(user_id);
        sql.and_where()
            .push("instr(' '||member_ids||' ',' '||")
            .push_bind(user_id)
            .push("||' ')>0");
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
    async fn try_next(&mut self) -> Result<Option<Unit>, Box<dyn StdError>> {
        self.offset += 1;
        Ok(None)
    }

    fn offset(&self) -> u64 {
        self.offset
    }
}

/// Transforms query conditions to the SQL builder.
fn build_where(sql: &mut Sql, cond: &QueryCond) {
    if let Some(value) = cond.unit_id {
        sql.and_where().push("unit_id=").push_bind(value);
    }
    if let Some(value) = cond.code {
        sql.and_where().push("code=").push_bind(value);
    }
    if let Some(value) = cond.owner_id {
        sql.and_where().push("owner_id=").push_bind(value);
    }
    if let Some(value) = cond.member_id {
        // Use LIKE because one ID will not be part of another ID.
        sql.and_where_like("member_ids", value);
    }
}

/// Transforms query conditions to the SQL builder.
fn build_list_where(sql: &mut Sql, cond: &ListQueryCond) {
    if let Some(value) = cond.owner_id {
        sql.and_where().push("owner_id=").push_bind(value);
    }
    if let Some(value) = cond.member_id {
        // Use LIKE because one ID will not be part of another ID.
        sql.and_where_like("member_ids", value);
    }
    if let Some(value) = cond.unit_id {
        sql.and_where().push("unit_id=").push_bind(value);
    }
    if let Some(value) = cond.code_contains {
        sql.and_where_like("code", value.to_lowercase().as_str());
    }
    if let Some(value) = cond.name_contains {
        sql.and_where_like("name", value.to_lowercase().as_str());
    }
}

/// Transforms model options to the SQL builder.
fn build_sort(sql: &mut Sql, opts: &ListOptions) {
    if let Some(sort_cond) = opts.sort.as_ref() {
        for cond in sort_cond.iter() {
            let key = match cond.key {
                SortKey::CreatedAt => "created_at",
                SortKey::ModifiedAt => "modified_at",
                SortKey::Code => "code",
                SortKey::Name => "name",
            };
            sql.order_by(key, cond.asc);
        }
    }
}

/// Transforms query conditions and the model object to the SQL builder.
fn build_update_where(sql: &mut Sql, cond: &UpdateQueryCond, updates: &Updates) -> bool {
    let mut count = 0;
    if let Some(value) = updates.modified_at.as_ref() {
        sql.set("modified_at").push_bind(value.as_millisecond());
        count += 1;
    }
    if let Some(value) = updates.owner_id.as_ref() {
        sql.set("owner_id").push_bind(value);
        count += 1;
    }
    if let Some(value) = updates.member_ids.as_ref() {
        sql.set("member_ids").push_bind(value.join(" "));
        count += 1;
    }
    if let Some(value) = updates.name.as_ref() {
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

    sql.and_where().push("unit_id=").push_bind(cond.unit_id);
    true
}
