use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use mongodb::{
    Cursor as MongoDbCursor, Database,
    action::Find,
    bson::{self, Bson, DateTime, Document, doc},
};
use serde::{Deserialize, Serialize};

use super::super::network_dldata::{
    Cursor, EXPIRES, ListOptions, ListQueryCond, NetworkDlData, NetworkDlDataModel, QueryCond,
    SortKey, UpdateQueryCond, Updates,
};
use super::{from_bson_time, to_bson_time};

/// Model instance.
pub struct Model {
    /// The associated database connection.
    conn: Arc<Database>,
}

/// Cursor instance.
struct DbCursor {
    /// The associated collection cursor.
    cursor: MongoDbCursor<Schema>,
    /// (Useless) only for Cursor trait implementation.
    offset: u64,
}

/// MongoDB schema.
#[derive(Deserialize, Serialize)]
struct Schema {
    #[serde(rename = "dataId")]
    pub data_id: String,
    pub proc: DateTime,
    #[serde(rename = "pub")]
    pub publish: DateTime,
    pub resp: Option<DateTime>,
    pub status: i32,
    #[serde(rename = "unitId")]
    pub unit_id: String,
    #[serde(rename = "deviceId")]
    pub device_id: String,
    #[serde(rename = "networkCode")]
    pub network_code: String,
    #[serde(rename = "networkAddr")]
    pub network_addr: String,
    pub profile: String,
    pub data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extension: Option<Document>,
}

const COL_NAME: &'static str = "networkDlData";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<Database>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl NetworkDlDataModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let indexes = vec![
            doc! {"name": "dataId_1", "key": {"dataId": 1}, "unique": true},
            doc! {"name": "status_1", "key": {"status": 1}},
            doc! {"name": "unitId_1", "key": {"unitId": 1}},
            doc! {"name": "deviceId_1", "key": {"deviceId": 1}},
            doc! {"name": "networkCode_1", "key": {"networkCode": 1}},
            doc! {"name": "networkAddr_1", "key": {"networkAddr": 1}},
            doc! {"name": "profile_1", "key": {"profile": 1}},
            doc! {"name": "proc_1", "key": {"proc": 1}, "expireAfterSeconds": EXPIRES},
            doc! {"name": "pub_1", "key": {"pub": 1}},
            doc! {"name": "resp_1", "key": {"resp": 1}},
        ];
        let command = doc! {
            "createIndexes": COL_NAME,
            "indexes": indexes,
        };
        self.conn.run_command(command).await?;
        Ok(())
    }

    async fn count(&self, cond: &ListQueryCond) -> Result<u64, Box<dyn StdError>> {
        let filter = get_list_query_filter(cond);
        let count = self
            .conn
            .collection::<Schema>(COL_NAME)
            .count_documents(filter)
            .await?;
        Ok(count)
    }

    async fn list(
        &self,
        opts: &ListOptions,
        cursor: Option<Box<dyn Cursor>>,
    ) -> Result<(Vec<NetworkDlData>, Option<Box<dyn Cursor>>), Box<dyn StdError>> {
        let mut cursor = match cursor {
            None => {
                let filter = get_list_query_filter(opts.cond);
                Box::new(DbCursor::new(
                    build_find_options(opts, self.conn.collection::<Schema>(COL_NAME).find(filter))
                        .await?,
                ))
            }
            Some(cursor) => cursor,
        };

        let mut count: u64 = 0;
        let mut list = Vec::new();
        while let Some(item) = cursor.try_next().await? {
            list.push(item);
            if let Some(cursor_max) = opts.cursor_max {
                count += 1;
                if count >= cursor_max {
                    return Ok((list, Some(cursor)));
                }
            }
        }
        Ok((list, None))
    }

    async fn add(&self, data: &NetworkDlData) -> Result<(), Box<dyn StdError>> {
        let item = Schema {
            data_id: data.data_id.clone(),
            proc: to_bson_time(&data.proc),
            publish: to_bson_time(&data.publish),
            resp: match data.resp {
                None => None,
                Some(resp) => Some(to_bson_time(&resp)),
            },
            status: data.status,
            unit_id: data.unit_id.clone(),
            device_id: data.device_id.clone(),
            network_code: data.network_code.clone(),
            network_addr: data.network_addr.clone(),
            profile: data.profile.clone(),
            data: data.data.clone(),
            extension: match data.extension.as_ref() {
                None => None,
                Some(extension) => Some(bson::serialize_to_document(extension)?),
            },
        };
        self.conn
            .collection::<Schema>(COL_NAME)
            .insert_one(item)
            .await?;
        Ok(())
    }

    async fn del(&self, cond: &QueryCond) -> Result<(), Box<dyn StdError>> {
        let filter = get_query_filter(cond);
        self.conn
            .collection::<Schema>(COL_NAME)
            .delete_many(filter)
            .await?;
        Ok(())
    }

    async fn update(
        &self,
        cond: &UpdateQueryCond,
        updates: &Updates,
    ) -> Result<(), Box<dyn StdError>> {
        let filter = get_update_query_filter(cond, updates.status);
        if let Some(updates) = get_update_doc(updates) {
            self.conn
                .collection::<Schema>(COL_NAME)
                .update_one(filter, updates)
                .await?;
        }
        return Ok(());
    }
}

impl DbCursor {
    /// To create the cursor instance with a collection cursor.
    pub fn new(cursor: MongoDbCursor<Schema>) -> Self {
        DbCursor { cursor, offset: 0 }
    }
}

#[async_trait]
impl Cursor for DbCursor {
    async fn try_next(&mut self) -> Result<Option<NetworkDlData>, Box<dyn StdError>> {
        if let Some(item) = self.cursor.try_next().await? {
            self.offset += 1;
            return Ok(Some(NetworkDlData {
                data_id: item.data_id,
                proc: from_bson_time(&item.proc),
                publish: from_bson_time(&item.publish),
                resp: match item.resp {
                    None => None,
                    Some(resp) => Some(from_bson_time(&resp)),
                },
                status: item.status,
                unit_id: item.unit_id,
                device_id: item.device_id,
                network_code: item.network_code,
                network_addr: item.network_addr,
                profile: item.profile,
                data: item.data,
                extension: match item.extension {
                    None => None,
                    Some(extension) => Some(bson::deserialize_from_document(extension)?),
                },
            }));
        }
        Ok(None)
    }

    fn offset(&self) -> u64 {
        self.offset
    }
}

/// Transforms query conditions to the MongoDB document.
fn get_query_filter(cond: &QueryCond) -> Document {
    let mut filter = Document::new();
    if let Some(value) = cond.unit_id {
        filter.insert("unitId", value);
    }
    if let Some(value) = cond.device_id {
        filter.insert("deviceId", value);
    }
    let mut time_doc = Document::new();
    if let Some(value) = cond.proc_gte {
        time_doc.insert("$gte", Bson::DateTime(to_bson_time(&value)));
    }
    if let Some(value) = cond.proc_lte {
        time_doc.insert("$lte", Bson::DateTime(to_bson_time(&value)));
    }
    if time_doc.len() > 0 {
        filter.insert("proc", time_doc);
    }
    filter
}

/// Transforms query conditions to the MongoDB document.
fn get_list_query_filter(cond: &ListQueryCond) -> Document {
    let mut filter = Document::new();
    if let Some(value) = cond.unit_id {
        filter.insert("unitId", value);
    }
    if let Some(value) = cond.device_id {
        filter.insert("deviceId", value);
    }
    if let Some(value) = cond.network_code {
        filter.insert("networkCode", value);
    }
    if let Some(value) = cond.network_addr {
        filter.insert("networkAddr", value);
    }
    if let Some(value) = cond.profile {
        filter.insert("profile", value);
    }
    let mut time_doc = Document::new();
    if let Some(value) = cond.proc_gte {
        time_doc.insert("$gte", Bson::DateTime(to_bson_time(&value)));
    }
    if let Some(value) = cond.proc_lte {
        time_doc.insert("$lte", Bson::DateTime(to_bson_time(&value)));
    }
    if time_doc.len() > 0 {
        filter.insert("proc", time_doc);
    }
    time_doc = Document::new();
    if let Some(value) = cond.pub_gte {
        time_doc.insert("$gte", Bson::DateTime(to_bson_time(&value)));
    }
    if let Some(value) = cond.pub_lte {
        time_doc.insert("$lte", Bson::DateTime(to_bson_time(&value)));
    }
    if time_doc.len() > 0 {
        filter.insert("pub", time_doc);
    }
    time_doc = Document::new();
    if let Some(value) = cond.resp_gte {
        time_doc.insert("$gte", Bson::DateTime(to_bson_time(&value)));
    }
    if let Some(value) = cond.resp_lte {
        time_doc.insert("$lte", Bson::DateTime(to_bson_time(&value)));
    }
    if time_doc.len() > 0 {
        filter.insert("resp", time_doc);
    }
    filter
}

/// Transforms model options to the options.
fn build_find_options<'a, T>(opts: &ListOptions, mut find: Find<'a, T>) -> Find<'a, T>
where
    T: Send + Sync,
{
    if let Some(offset) = opts.offset {
        find = find.skip(offset);
    }
    if let Some(limit) = opts.limit {
        if limit > 0 {
            find = find.limit(limit as i64);
        }
    }
    if let Some(sort_list) = opts.sort.as_ref() {
        if sort_list.len() > 0 {
            let mut sort_opts = Document::new();
            for cond in sort_list.iter() {
                let key = match cond.key {
                    SortKey::Proc => "proc",
                    SortKey::Pub => "pub",
                    SortKey::Resp => "resp",
                    SortKey::NetworkCode => "networkCode",
                    SortKey::NetworkAddr => "networkAddr",
                };
                if cond.asc {
                    sort_opts.insert(key.to_string(), 1);
                } else {
                    sort_opts.insert(key.to_string(), -1);
                }
            }
            find = find.sort(sort_opts);
        }
    }
    find
}

/// Transforms query conditions to the MongoDB document.
fn get_update_query_filter(cond: &UpdateQueryCond, status: i32) -> Document {
    let mut document = doc! {"dataId": cond.data_id};
    if status >= 0 {
        document.insert("status", doc! {"$ne": 0});
    } else {
        document.insert("status", doc! {"$lt": status});
    }
    document
}

/// Transforms the model object to the MongoDB document.
fn get_update_doc(updates: &Updates) -> Option<Document> {
    let document = doc! {
        "resp": to_bson_time(&updates.resp),
        "status": updates.status,
    };
    Some(doc! {"$set": document})
}
