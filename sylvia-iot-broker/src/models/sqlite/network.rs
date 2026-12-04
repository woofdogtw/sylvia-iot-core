use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use sqlx::SqlitePool;

use super::{
    super::network::{
        Cursor, ListOptions, ListQueryCond, Network, NetworkModel, QueryCond, SortKey,
        UpdateQueryCond, Updates,
    },
    Sql,
};
use sylvia_iot_corelib::{msg::Format, timestamp};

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
    network_id: String,
    code: String,
    /// use empty string as NULL because duplicate `(unit_id=NULL,code="code")` is allowed.
    unit_id: String,
    /// use empty string as NULL.
    unit_code: String,
    /// i64 as time tick from Epoch in milliseconds.
    created_at: i64,
    /// i64 as time tick from Epoch in milliseconds.
    modified_at: i64,
    host_uri: String,
    format: String,
    name: String,
    info: String,
}

/// Use "COUNT(*)" instead of "COUNT(fields...)" to simplify the implementation.
#[derive(sqlx::FromRow)]
struct CountSchema {
    #[sqlx(rename = "COUNT(*)")]
    count: i64,
}

const TABLE_NAME: &'static str = "network";
const FIELDS: &'static [&'static str] = &[
    "network_id",
    "code",
    "unit_id",
    "unit_code",
    "created_at",
    "modified_at",
    "host_uri",
    "format",
    "name",
    "info",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS network (\
    network_id TEXT NOT NULL UNIQUE,\
    code TEXT NOT NULL,\
    unit_id TEXT NOT NULL,\
    unit_code TEXT NOT NULL,\
    created_at INTEGER NOT NULL,\
    modified_at INTEGER NOT NULL,\
    host_uri TEXT NOT NULL,\
    format TEXT NOT NULL DEFAULT 'json',\
    name TEXT NOT NULL,\
    info TEXT,\
    UNIQUE (unit_id,code),\
    PRIMARY KEY (network_id))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl NetworkModel for Model {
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
    ) -> Result<(Vec<Network>, Option<Box<dyn Cursor>>), Box<dyn StdError>> {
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
            list.push(Network {
                network_id: row.network_id,
                code: row.code,
                unit_id: match row.unit_id.len() {
                    0 => None,
                    _ => Some(row.unit_id),
                },
                unit_code: match row.unit_code.len() {
                    0 => None,
                    _ => Some(row.unit_code),
                },
                created_at: timestamp::from_millis(row.created_at),
                modified_at: timestamp::from_millis(row.modified_at),
                host_uri: row.host_uri,
                format: Format::from_name(row.format.as_str()).unwrap_or(Format::Json),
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

    async fn get(&self, cond: &QueryCond) -> Result<Option<Network>, Box<dyn StdError>> {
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

        Ok(Some(Network {
            network_id: row.network_id,
            code: row.code,
            unit_id: match row.unit_id.len() {
                0 => None,
                _ => Some(row.unit_id),
            },
            unit_code: match row.unit_code.len() {
                0 => None,
                _ => Some(row.unit_code),
            },
            created_at: timestamp::from_millis(row.created_at),
            modified_at: timestamp::from_millis(row.modified_at),
            host_uri: row.host_uri,
            format: Format::from_name(row.format.as_str()).unwrap_or(Format::Json),
            name: row.name,
            info: serde_json::from_str(row.info.as_str())?,
        }))
    }

    async fn add(&self, network: &Network) -> Result<(), Box<dyn StdError>> {
        let info = match serde_json::to_string(&network.info) {
            Err(_) => "{}".to_string(),
            Ok(value) => value,
        };
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(network.network_id.as_str())
            .push_bind(network.code.as_str())
            .push_bind(network.unit_id.as_deref().unwrap_or(""))
            .push_bind(network.unit_code.as_deref().unwrap_or(""))
            .push_bind(network.created_at.as_millisecond())
            .push_bind(network.modified_at.as_millisecond())
            .push_bind(network.host_uri.as_str())
            .push_bind(network.format.as_str())
            .push_bind(network.name.as_str())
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
}

impl DbCursor {
    /// To create the cursor instance.
    pub fn new() -> Self {
        DbCursor { offset: 0 }
    }
}

#[async_trait]
impl Cursor for DbCursor {
    async fn try_next(&mut self) -> Result<Option<Network>, Box<dyn StdError>> {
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
        sql.and_where()
            .push("unit_id=")
            .push_bind(value.unwrap_or(""));
    }
    if let Some(value) = cond.network_id {
        sql.and_where().push("network_id=").push_bind(value);
    }
    if let Some(value) = cond.code {
        sql.and_where().push("code=").push_bind(value);
    }
}

/// Transforms query conditions to the SQL builder.
fn build_list_where(sql: &mut Sql, cond: &ListQueryCond) {
    if let Some(value) = cond.unit_id {
        sql.and_where()
            .push("unit_id=")
            .push_bind(value.unwrap_or(""));
    }
    if let Some(value) = cond.network_id {
        sql.and_where().push("network_id=").push_bind(value);
    }
    if let Some(value) = cond.code {
        sql.and_where().push("code=").push_bind(value);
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
    if let Some(value) = updates.host_uri.as_ref() {
        sql.set("host_uri").push_bind(*value);
        count += 1;
    }
    if let Some(value) = updates.format.as_ref() {
        sql.set("format").push_bind(value.as_str());
        count += 1;
    }
    if let Some(value) = updates.name.as_ref() {
        sql.set("name").push_bind(*value);
        count += 1;
    }
    if let Some(value) = updates.info {
        let value = match serde_json::to_string(value) {
            Err(_) => "{}".to_string(),
            Ok(value) => value,
        };
        sql.set("info").push_bind(value);
        count += 1;
    }
    if count == 0 {
        return false;
    }

    sql.and_where()
        .push("network_id=")
        .push_bind(cond.network_id);
    true
}
