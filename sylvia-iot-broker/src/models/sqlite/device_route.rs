use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use sqlx::SqlitePool;

use super::{
    super::device_route::{
        Cursor, DeviceRoute, DeviceRouteModel, ListOptions, ListQueryCond, QueryCond, SortKey,
        UpdateQueryCond, Updates,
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
    route_id: String,
    unit_id: String,
    unit_code: String,
    application_id: String,
    application_code: String,
    device_id: String,
    network_id: String,
    network_code: String,
    network_addr: String,
    profile: String,
    /// i64 as time tick from Epoch in milliseconds.
    created_at: i64,
    /// i64 as time tick from Epoch in milliseconds.
    modified_at: i64,
}

/// Use "COUNT(*)" instead of "COUNT(fields...)" to simplify the implementation.
#[derive(sqlx::FromRow)]
struct CountSchema {
    #[sqlx(rename = "COUNT(*)")]
    count: i64,
}

const TABLE_NAME: &'static str = "device_route";
const FIELDS: &'static [&'static str] = &[
    "route_id",
    "unit_id",
    "unit_code",
    "application_id",
    "application_code",
    "device_id",
    "network_id",
    "network_code",
    "network_addr",
    "profile",
    "created_at",
    "modified_at",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS device_route (\
    route_id TEXT NOT NULL UNIQUE,\
    unit_id TEXT NOT NULL,\
    unit_code TEXT NOT NULL,\
    application_id TEXT NOT NULL,\
    application_code TEXT NOT NULL,\
    device_id TEXT NOT NULL,\
    network_id TEXT NOT NULL,\
    network_code TEXT NOT NULL,\
    network_addr TEXT NOT NULL,\
    profile TEXT NOT NULL,\
    created_at INTEGER NOT NULL,\
    modified_at INTEGER NOT NULL,\
    UNIQUE (application_id,device_id),\
    PRIMARY KEY (route_id))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl DeviceRouteModel for Model {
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
    ) -> Result<(Vec<DeviceRoute>, Option<Box<dyn Cursor>>), Box<dyn StdError>> {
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
            list.push(DeviceRoute {
                route_id: row.route_id,
                unit_id: row.unit_id,
                unit_code: row.unit_code,
                application_id: row.application_id,
                application_code: row.application_code,
                device_id: row.device_id,
                network_id: row.network_id,
                network_code: row.network_code,
                network_addr: row.network_addr,
                profile: row.profile,
                created_at: timestamp::from_millis(row.created_at),
                modified_at: timestamp::from_millis(row.modified_at),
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

    async fn get(&self, route_id: &str) -> Result<Option<DeviceRoute>, Box<dyn StdError>> {
        let mut sql = Sql::select(TABLE_NAME, FIELDS);
        sql.and_where().push("route_id=").push_bind(route_id);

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

        Ok(Some(DeviceRoute {
            route_id: row.route_id,
            unit_id: row.unit_id,
            unit_code: row.unit_code,
            application_id: row.application_id,
            application_code: row.application_code,
            device_id: row.device_id,
            network_id: row.network_id,
            network_code: row.network_code,
            network_addr: row.network_addr,
            profile: row.profile,
            created_at: timestamp::from_millis(row.created_at),
            modified_at: timestamp::from_millis(row.modified_at),
        }))
    }

    async fn add(&self, route: &DeviceRoute) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(route.route_id.as_str())
            .push_bind(route.unit_id.as_str())
            .push_bind(route.unit_code.as_str())
            .push_bind(route.application_id.as_str())
            .push_bind(route.application_code.as_str())
            .push_bind(route.device_id.as_str())
            .push_bind(route.network_id.as_str())
            .push_bind(route.network_code.as_str())
            .push_bind(route.network_addr.as_str())
            .push_bind(route.profile.as_str())
            .push_bind(route.created_at.as_millisecond())
            .push_bind(route.modified_at.as_millisecond())
            .push_unseparated(")");
        let _ = sql.builder.build().execute(self.conn.as_ref()).await?;
        Ok(())
    }

    async fn add_bulk(&self, routes: &Vec<DeviceRoute>) -> Result<(), Box<dyn StdError>> {
        if routes.is_empty() {
            return Ok(());
        }

        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push_values(routes.iter(), |mut b, route| {
                b.push_bind(route.route_id.as_str())
                    .push_bind(route.unit_id.as_str())
                    .push_bind(route.unit_code.as_str())
                    .push_bind(route.application_id.as_str())
                    .push_bind(route.application_code.as_str())
                    .push_bind(route.device_id.as_str())
                    .push_bind(route.network_id.as_str())
                    .push_bind(route.network_code.as_str())
                    .push_bind(route.network_addr.as_str())
                    .push_bind(route.profile.as_str())
                    .push_bind(route.created_at.as_millisecond())
                    .push_bind(route.modified_at.as_millisecond());
            })
            .push(" ON CONFLICT DO NOTHING");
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
    async fn try_next(&mut self) -> Result<Option<DeviceRoute>, Box<dyn StdError>> {
        self.offset += 1;
        Ok(None)
    }

    fn offset(&self) -> u64 {
        self.offset
    }
}

/// Transforms query conditions to the SQL builder.
fn build_where(sql: &mut Sql, cond: &QueryCond) {
    if let Some(value) = cond.route_id {
        sql.and_where().push("route_id=").push_bind(value);
    }
    if let Some(value) = cond.unit_id {
        sql.and_where().push("unit_id=").push_bind(value);
    }
    if let Some(value) = cond.application_id {
        sql.and_where().push("application_id=").push_bind(value);
    }
    if let Some(value) = cond.network_id {
        sql.and_where().push("network_id=").push_bind(value);
    }
    if let Some(value) = cond.device_id {
        sql.and_where().push("device_id=").push_bind(value);
    }
    if let Some(value) = cond.network_addrs {
        let mut values = sql.and_where().push("network_addr IN (").separated(",");
        for x in value.iter() {
            values.push_bind(*x);
        }
        values.push_unseparated(")");
    }
}

/// Transforms query conditions to the SQL builder.
fn build_list_where(sql: &mut Sql, cond: &ListQueryCond) {
    if let Some(value) = cond.route_id {
        sql.and_where().push("route_id=").push_bind(value);
    }
    if let Some(value) = cond.unit_id {
        sql.and_where().push("unit_id=").push_bind(value);
    }
    if let Some(value) = cond.unit_code {
        sql.and_where().push("unit_code=").push_bind(value);
    }
    if let Some(value) = cond.application_id {
        sql.and_where().push("application_id=").push_bind(value);
    }
    if let Some(value) = cond.application_code {
        sql.and_where().push("application_code=").push_bind(value);
    }
    if let Some(value) = cond.network_id {
        sql.and_where().push("network_id=").push_bind(value);
    }
    if let Some(value) = cond.network_code {
        sql.and_where().push("network_code=").push_bind(value);
    }
    if let Some(value) = cond.network_addr {
        sql.and_where().push("network_addr=").push_bind(value);
    }
    if let Some(value) = cond.network_addrs {
        let mut values = sql.and_where().push("network_addr IN (").separated(",");
        for x in value.iter() {
            values.push_bind(*x);
        }
        values.push_unseparated(")");
    }
    if let Some(value) = cond.device_id {
        sql.and_where().push("device_id=").push_bind(value);
    }
}

/// Transforms model options to the SQL builder.
fn build_sort(sql: &mut Sql, opts: &ListOptions) {
    if let Some(sort_cond) = opts.sort.as_ref() {
        for cond in sort_cond.iter() {
            let key = match cond.key {
                SortKey::CreatedAt => "created_at",
                SortKey::ModifiedAt => "modified_at",
                SortKey::ApplicationCode => "application_code",
                SortKey::NetworkCode => "network_code",
                SortKey::NetworkAddr => "network_addr",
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
    if let Some(value) = updates.profile.as_ref() {
        sql.set("profile").push_bind(value);
        count += 1;
    }
    if count == 0 {
        return false;
    }

    sql.and_where().push("device_id=").push_bind(cond.device_id);
    true
}
