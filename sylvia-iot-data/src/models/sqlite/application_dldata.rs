use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use sqlx::SqlitePool;

use super::{
    super::application_dldata::{
        ApplicationDlData, ApplicationDlDataModel, Cursor, ListOptions, ListQueryCond, QueryCond,
        SortKey, UpdateQueryCond, Updates,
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
    pub proc: i64,
    /// i64 as time tick from Epoch in milliseconds.
    pub resp: Option<i64>,
    pub status: i32,
    pub unit_id: String,
    /// use empty string as NULL.
    pub device_id: String,
    /// use empty string as NULL.
    pub network_code: String,
    /// use empty string as NULL.
    pub network_addr: String,
    pub profile: String,
    pub data: String,
    /// use empty string as NULL.
    pub extension: String,
}

/// Use "COUNT(*)" instead of "COUNT(fields...)" to simplify the implementation.
#[derive(sqlx::FromRow)]
struct CountSchema {
    #[sqlx(rename = "COUNT(*)")]
    count: i64,
}

const TABLE_NAME: &'static str = "application_dldata";
const FIELDS: &'static [&'static str] = &[
    "data_id",
    "proc",
    "resp",
    "status",
    "unit_id",
    "device_id",
    "network_code",
    "network_addr",
    "profile",
    "data",
    "extension",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS application_dldata (\
    data_id TEXT NOT NULL UNIQUE,\
    proc INTEGER NOT NULL,\
    resp INTEGER,\
    status INTEGER NOT NULL,\
    unit_id TEXT NOT NULL,\
    device_id TEXT NOT NULL,\
    network_code TEXT NOT NULL,\
    network_addr TEXT NOT NULL,\
    profile TEXT NOT NULL,\
    data TEXT NOT NULL,\
    extension TEXT NOT NULL,\
    PRIMARY KEY (data_id))";
/// The fields to update when the result was added before the data.
const UPSERT_DATA_SQL: &'static str = " \
    ON CONFLICT(data_id) DO \
    UPDATE SET \
        proc=excluded.proc,\
        unit_id=excluded.unit_id,\
        device_id=excluded.device_id,\
        network_code=excluded.network_code,\
        network_addr=excluded.network_addr,\
        profile=excluded.profile,\
        data=excluded.data,\
        extension=excluded.extension";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl ApplicationDlDataModel for Model {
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
    ) -> Result<(Vec<ApplicationDlData>, Option<Box<dyn Cursor>>), Box<dyn StdError>> {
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
            list.push(ApplicationDlData {
                data_id: row.data_id,
                proc: timestamp::from_millis(row.proc),
                resp: match row.resp {
                    None => None,
                    Some(resp) => Some(timestamp::from_millis(resp)),
                },
                status: row.status,
                unit_id: row.unit_id,
                device_id: match row.device_id.len() {
                    0 => None,
                    _ => Some(row.device_id),
                },
                network_code: match row.network_code.len() {
                    0 => None,
                    _ => Some(row.network_code),
                },
                network_addr: match row.network_addr.len() {
                    0 => None,
                    _ => Some(row.network_addr),
                },
                profile: row.profile,
                data: row.data,
                extension: match row.extension.len() {
                    0 => None,
                    _ => serde_json::from_str(row.extension.as_str())?,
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

    async fn add(&self, data: &ApplicationDlData) -> Result<(), Box<dyn StdError>> {
        let extension = match data.extension.as_ref() {
            None => "".to_string(),
            Some(extension) => match serde_json::to_string(extension) {
                Err(_) => "{}".to_string(),
                Ok(value) => value,
            },
        };
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(data.data_id.as_str())
            .push_bind(data.proc.as_millisecond())
            .push_bind(data.resp.map(|resp| resp.as_millisecond()))
            .push_bind(data.status)
            .push_bind(data.unit_id.as_str())
            .push_bind(data.device_id.as_deref().unwrap_or(""))
            .push_bind(data.network_code.as_deref().unwrap_or(""))
            .push_bind(data.network_addr.as_deref().unwrap_or(""))
            .push_bind(data.profile.as_str())
            .push_bind(data.data.as_str())
            .push_bind(extension)
            .push_unseparated(")");
        sql.builder.push(UPSERT_DATA_SQL);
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
        // Add the item with the result only if the result is processed before the data.
        let resp = updates.resp.as_millisecond();
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(cond.data_id)
            .push_bind(resp)
            .push_bind(resp)
            .push_bind(updates.status)
            .push_bind("")
            .push_bind("")
            .push_bind("")
            .push_bind("")
            .push_bind("")
            .push_bind("")
            .push_bind("")
            .push_unseparated(")");
        sql.builder
            .push(" ON CONFLICT(data_id) DO UPDATE SET resp=excluded.resp,status=excluded.status")
            .push(match updates.status >= 0 {
                true => " WHERE status!=0",
                false => " WHERE status<excluded.status",
            });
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
    async fn try_next(&mut self) -> Result<Option<ApplicationDlData>, Box<dyn StdError>> {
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
    if let Some(value) = cond.device_id {
        sql.and_where().push("device_id=").push_bind(value);
    }
    if let Some(value) = cond.network_code {
        sql.and_where().push("network_code=").push_bind(value);
    }
    if let Some(value) = cond.network_addr {
        sql.and_where().push("network_addr=").push_bind(value);
    }
    if let Some(value) = cond.proc_gte {
        sql.and_where()
            .push("proc>=")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.proc_lte {
        sql.and_where()
            .push("proc<=")
            .push_bind(value.as_millisecond());
    }
}

/// Transforms query conditions to the SQL builder.
fn build_list_where(sql: &mut Sql, cond: &ListQueryCond) {
    if let Some(value) = cond.unit_id {
        sql.and_where().push("unit_id=").push_bind(value);
    }
    if let Some(value) = cond.device_id {
        sql.and_where().push("device_id=").push_bind(value);
    }
    if let Some(value) = cond.network_code {
        sql.and_where().push("network_code=").push_bind(value);
    }
    if let Some(value) = cond.network_addr {
        sql.and_where().push("network_addr=").push_bind(value);
    }
    if let Some(value) = cond.profile {
        sql.and_where().push("profile=").push_bind(value);
    }
    if let Some(value) = cond.proc_gte {
        sql.and_where()
            .push("proc>=")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.proc_lte {
        sql.and_where()
            .push("proc<=")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.resp_gte {
        sql.and_where()
            .push("resp>=")
            .push_bind(value.as_millisecond());
    }
    if let Some(value) = cond.resp_lte {
        sql.and_where()
            .push("resp<=")
            .push_bind(value.as_millisecond());
    }
}

/// Transforms model options to the SQL builder.
fn build_sort(sql: &mut Sql, opts: &ListOptions) {
    if let Some(sort_cond) = opts.sort.as_ref() {
        for cond in sort_cond.iter() {
            let key = match cond.key {
                SortKey::Proc => "proc",
                SortKey::Resp => "resp",
                SortKey::NetworkCode => "network_code",
                SortKey::NetworkAddr => "network_addr",
            };
            sql.order_by(key, cond.asc);
        }
    }
}
