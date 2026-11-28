use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use sqlx::SqlitePool;

use super::{
    super::coremgr_opdata::{
        CoremgrOpData, CoremgrOpDataModel, Cursor, ListOptions, ListQueryCond, QueryCond, SortKey,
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
    pub data_id: String,
    /// i64 as time tick from Epoch in milliseconds.
    pub req_time: i64,
    /// i64 as time tick from Epoch in milliseconds.
    pub res_time: i64,
    pub latency_ms: i64,
    pub status: i32,
    pub source_ip: String,
    pub method: String,
    pub path: String,
    /// use empty string as NULL.
    pub body: String,
    pub user_id: String,
    pub client_id: String,
    /// use empty string as NULL.
    pub err_code: String,
    /// use empty string as NULL.
    pub err_message: String,
}

/// Use "COUNT(*)" instead of "COUNT(fields...)" to simplify the implementation.
#[derive(sqlx::FromRow)]
struct CountSchema {
    #[sqlx(rename = "COUNT(*)")]
    count: i64,
}

const TABLE_NAME: &'static str = "coremgr_opdata";
const FIELDS: &'static [&'static str] = &[
    "data_id",
    "req_time",
    "res_time",
    "latency_ms",
    "status",
    "source_ip",
    "method",
    "path",
    "body",
    "user_id",
    "client_id",
    "err_code",
    "err_message",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS coremgr_opdata (\
    data_id TEXT NOT NULL UNIQUE,\
    req_time INTEGER NOT NULL,\
    res_time INTEGER NOT NULL,\
    latency_ms INTEGER NOT NULL,\
    status INTEGER NOT NULL,\
    source_ip TEXT NOT NULL,\
    method TEXT NOT NULL,\
    path TEXT NOT NULL,\
    body TEXT NOT NULL,\
    user_id TEXT NOT NULL,\
    client_id TEXT NOT NULL,\
    err_code TEXT NOT NULL,\
    err_message TEXT NOT NULL)";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl CoremgrOpDataModel for Model {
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
    ) -> Result<(Vec<CoremgrOpData>, Option<Box<dyn Cursor>>), Box<dyn StdError>> {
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
            list.push(CoremgrOpData {
                data_id: row.data_id,
                req_time: timestamp::from_millis(row.req_time),
                res_time: timestamp::from_millis(row.res_time),
                latency_ms: row.latency_ms,
                status: row.status,
                source_ip: row.source_ip,
                method: row.method,
                path: row.path,
                body: match row.body.len() {
                    0 => None,
                    _ => Some(serde_json::from_str(row.body.as_str())?),
                },
                user_id: row.user_id,
                client_id: row.client_id,
                err_code: match row.err_code.len() {
                    0 => None,
                    _ => Some(row.err_code),
                },
                err_message: match row.err_message.len() {
                    0 => None,
                    _ => Some(row.err_message),
                },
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

    async fn add(&self, data: &CoremgrOpData) -> Result<(), Box<dyn StdError>> {
        let body = match data.body.as_ref() {
            None => "".to_string(),
            Some(body) => match serde_json::to_string(body) {
                Err(_) => "{}".to_string(),
                Ok(value) => value,
            },
        };
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(data.data_id.as_str())
            .push_bind(data.req_time.as_millisecond())
            .push_bind(data.res_time.as_millisecond())
            .push_bind(data.latency_ms)
            .push_bind(data.status)
            .push_bind(data.source_ip.as_str())
            .push_bind(data.method.as_str())
            .push_bind(data.path.as_str())
            .push_bind(body)
            .push_bind(data.user_id.as_str())
            .push_bind(data.client_id.as_str())
            .push_bind(data.err_code.as_deref().unwrap_or(""))
            .push_bind(data.err_message.as_deref().unwrap_or(""))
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
}

impl DbCursor {
    /// To create the cursor instance.
    pub fn new() -> Self {
        DbCursor { offset: 0 }
    }
}

#[async_trait]
impl Cursor for DbCursor {
    async fn try_next(&mut self) -> Result<Option<CoremgrOpData>, Box<dyn StdError>> {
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
    if let Some(value) = cond.client_id {
        sql.and_where().push("client_id=").push_bind(value);
    }
    if let Some(value) = cond.req_gte {
        sql.and_where()
            .push("req_time>=")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.req_lte {
        sql.and_where()
            .push("req_time<=")
            .push_bind(value.as_millisecond());
    }
}

/// Transforms query conditions to the SQL builder.
fn build_list_where(sql: &mut Sql, cond: &ListQueryCond) {
    if let Some(value) = cond.user_id {
        sql.and_where().push("user_id=").push_bind(value);
    }
    if let Some(value) = cond.client_id {
        sql.and_where().push("client_id=").push_bind(value);
    }
    if let Some(value) = cond.req_gte {
        sql.and_where()
            .push("req_time>=")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.req_lte {
        sql.and_where()
            .push("req_time<=")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.res_gte {
        sql.and_where()
            .push("res_time>=")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.res_lte {
        sql.and_where()
            .push("res_time<=")
            .push_bind(value.as_millisecond());
    }
}

/// Transforms model options to the SQL builder.
fn build_sort(sql: &mut Sql, opts: &ListOptions) {
    if let Some(sort_cond) = opts.sort.as_ref() {
        for cond in sort_cond.iter() {
            let key = match cond.key {
                SortKey::ReqTime => "req_time",
                SortKey::ResTime => "res_time",
                SortKey::Latency => "latency_ms",
            };
            sql.order_by(key, cond.asc);
        }
    }
}
