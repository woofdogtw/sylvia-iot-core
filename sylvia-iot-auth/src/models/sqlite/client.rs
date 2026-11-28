use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use sqlx::SqlitePool;

use super::{
    super::client::{
        Client, ClientModel, Cursor, ListOptions, ListQueryCond, QueryCond, SortKey,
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
    client_id: String,
    /// i64 as time tick from Epoch in milliseconds.
    created_at: i64,
    /// i64 as time tick from Epoch in milliseconds.
    modified_at: i64,
    client_secret: Option<String>,
    redirect_uris: String,
    /// Space-separated value such as `scope1 scope2`.
    scopes: String,
    user_id: String,
    name: String,
    image_url: Option<String>,
}

/// Use "COUNT(*)" instead of "COUNT(fields...)" to simplify the implementation.
#[derive(sqlx::FromRow)]
struct CountSchema {
    #[sqlx(rename = "COUNT(*)")]
    count: i64,
}

const TABLE_NAME: &'static str = "client";
const FIELDS: &'static [&'static str] = &[
    "client_id",
    "created_at",
    "modified_at",
    "client_secret",
    "redirect_uris",
    "scopes",
    "user_id",
    "name",
    "image_url",
];
const TABLE_INIT_SQL: &'static str = "\
    CREATE TABLE IF NOT EXISTS client (\
    client_id TEXT NOT NULL UNIQUE,\
    created_at INTEGER NOT NULL,\
    modified_at INTEGER NOT NULL,\
    client_secret TEXT,\
    redirect_uris TEXT NOT NULL,\
    scopes TEXT NOT NULL,\
    user_id TEXT NOT NULL,\
    name TEXT NOT NULL,\
    image_url TEXT,\
    PRIMARY KEY (client_id))";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<SqlitePool>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl ClientModel for Model {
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
    ) -> Result<(Vec<Client>, Option<Box<dyn Cursor>>), Box<dyn StdError>> {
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
            let redirect_uris = row
                .redirect_uris
                .split(" ")
                .filter_map(|x| {
                    if x.len() > 0 {
                        Some(x.to_string())
                    } else {
                        None
                    }
                })
                .collect();
            let scopes = row
                .scopes
                .split(" ")
                .filter_map(|x| {
                    if x.len() > 0 {
                        Some(x.to_string())
                    } else {
                        None
                    }
                })
                .collect();
            list.push(Client {
                client_id: row.client_id,
                created_at: timestamp::from_millis(row.created_at),
                modified_at: timestamp::from_millis(row.modified_at),
                client_secret: row.client_secret,
                redirect_uris,
                scopes,
                user_id: row.user_id,
                name: row.name,
                image_url: row.image_url,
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

    async fn get(&self, cond: &QueryCond) -> Result<Option<Client>, Box<dyn StdError>> {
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

        let redirect_uris = row
            .redirect_uris
            .split(" ")
            .filter_map(|x| {
                if x.len() > 0 {
                    Some(x.to_string())
                } else {
                    None
                }
            })
            .collect();
        let scopes = row
            .scopes
            .split(" ")
            .filter_map(|x| {
                if x.len() > 0 {
                    Some(x.to_string())
                } else {
                    None
                }
            })
            .collect();
        Ok(Some(Client {
            client_id: row.client_id,
            created_at: timestamp::from_millis(row.created_at),
            modified_at: timestamp::from_millis(row.modified_at),
            client_secret: row.client_secret,
            redirect_uris,
            scopes,
            user_id: row.user_id,
            name: row.name,
            image_url: row.image_url,
        }))
    }

    async fn add(&self, client: &Client) -> Result<(), Box<dyn StdError>> {
        let mut sql = Sql::insert(TABLE_NAME, FIELDS);
        sql.builder
            .push("VALUES (")
            .separated(",")
            .push_bind(client.client_id.as_str())
            .push_bind(client.created_at.as_millisecond())
            .push_bind(client.modified_at.as_millisecond())
            .push_bind(client.client_secret.as_deref())
            .push_bind(client.redirect_uris.join(" "))
            .push_bind(client.scopes.join(" "))
            .push_bind(client.user_id.as_str())
            .push_bind(client.name.as_str())
            .push_bind(client.image_url.as_deref())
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
    async fn try_next(&mut self) -> Result<Option<Client>, Box<dyn StdError>> {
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
}

/// Transforms query conditions to the SQL builder.
fn build_list_where(sql: &mut Sql, cond: &ListQueryCond) {
    if let Some(value) = cond.user_id {
        sql.and_where().push("user_id=").push_bind(value);
    }
    if let Some(value) = cond.client_id {
        sql.and_where().push("client_id=").push_bind(value);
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
                SortKey::CreatedAt => "created_at",
                SortKey::ModifiedAt => "modified_at",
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
    if let Some(value) = updates.client_secret.as_ref() {
        sql.set("client_secret").push_bind(value.as_deref());
        count += 1;
    }
    if let Some(value) = updates.redirect_uris.as_ref() {
        sql.set("redirect_uris").push_bind(value.join(" "));
        count += 1;
    }
    if let Some(value) = updates.scopes.as_ref() {
        sql.set("scopes").push_bind(value.join(" "));
        count += 1;
    }
    if let Some(value) = updates.name.as_ref() {
        sql.set("name").push_bind(value);
        count += 1;
    }
    if let Some(value) = updates.image_url.as_ref() {
        sql.set("image_url").push_bind(*value);
        count += 1;
    }
    if count == 0 {
        return false;
    }

    sql.and_where().push("user_id=").push_bind(cond.user_id);
    sql.and_where().push("client_id=").push_bind(cond.client_id);
    true
}
