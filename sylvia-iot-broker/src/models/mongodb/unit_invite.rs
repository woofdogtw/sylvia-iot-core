use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use jiff::Timestamp;
use mongodb::{
    Database,
    bson::{DateTime, Document, doc},
};
use serde::{Deserialize, Serialize};

use super::super::unit_invite::{QueryCond, UnitInvite, UnitInviteModel};
use super::{from_bson_time, to_bson_time};

/// Model instance.
pub struct Model {
    /// The associated database connection.
    conn: Arc<Database>,
}

/// MongoDB schema.
#[derive(Deserialize, Serialize)]
struct Schema {
    #[serde(rename = "inviteId")]
    invite_id: String,
    #[serde(rename = "unitId")]
    unit_id: String,
    #[serde(rename = "codeHash")]
    code_hash: String,
    #[serde(rename = "createdAt")]
    created_at: DateTime,
    #[serde(rename = "expiredAt")]
    expired_at: DateTime,
    #[serde(rename = "createdBy")]
    created_by: String,
    #[serde(rename = "maxUses")]
    max_uses: i64,
    #[serde(rename = "remainingUses")]
    remaining_uses: i64,
}

const COL_NAME: &'static str = "unitInvite";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<Database>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl UnitInviteModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let indexes = vec![
            doc! {"name": "inviteId_1", "key": {"inviteId": 1}, "unique": true},
            doc! {"name": "unitId_1", "key": {"unitId": 1}},
            doc! {"name": "codeHash_1", "key": {"codeHash": 1}, "unique": true},
            doc! {"name": "createdAt_1", "key": {"createdAt": 1}},
            doc! {"name": "expiredAt_1", "key": {"expiredAt": 1}},
        ];
        let command = doc! {
            "createIndexes": COL_NAME,
            "indexes": indexes,
        };
        self.conn.run_command(command).await?;
        Ok(())
    }

    async fn list(&self, unit_id: &str) -> Result<Vec<UnitInvite>, Box<dyn StdError>> {
        let mut cursor = self
            .conn
            .collection::<Schema>(COL_NAME)
            .find(doc! {"unitId": unit_id})
            .sort(doc! {"createdAt": 1})
            .await?;
        let mut list = vec![];
        while let Some(item) = cursor.try_next().await? {
            list.push(to_invite(item));
        }
        Ok(list)
    }

    async fn get(&self, cond: &QueryCond) -> Result<Option<UnitInvite>, Box<dyn StdError>> {
        let mut cursor = self
            .conn
            .collection::<Schema>(COL_NAME)
            .find(get_query_filter(cond))
            .await?;
        match cursor.try_next().await? {
            None => Ok(None),
            Some(item) => Ok(Some(to_invite(item))),
        }
    }

    async fn add(&self, invite: &UnitInvite) -> Result<(), Box<dyn StdError>> {
        let item = Schema {
            invite_id: invite.invite_id.clone(),
            unit_id: invite.unit_id.clone(),
            code_hash: invite.code_hash.clone(),
            created_at: to_bson_time(&invite.created_at),
            expired_at: to_bson_time(&invite.expired_at),
            created_by: invite.created_by.clone(),
            max_uses: invite.max_uses as i64,
            remaining_uses: invite.remaining_uses as i64,
        };
        self.conn
            .collection::<Schema>(COL_NAME)
            .insert_one(item)
            .await?;
        Ok(())
    }

    async fn del(&self, cond: &QueryCond) -> Result<(), Box<dyn StdError>> {
        self.conn
            .collection::<Schema>(COL_NAME)
            .delete_many(get_query_filter(cond))
            .await?;
        Ok(())
    }

    async fn use_once(&self, invite_id: &str, now: Timestamp) -> Result<bool, Box<dyn StdError>> {
        let filter = doc! {
            "inviteId": invite_id,
            "remainingUses": {"$gt": 0},
            "expiredAt": {"$gt": to_bson_time(&now)},
        };
        let result = self
            .conn
            .collection::<Schema>(COL_NAME)
            .update_one(filter, doc! {"$inc": {"remainingUses": -1}})
            .await?;
        Ok(result.modified_count > 0)
    }
}

/// Transforms query conditions to the MongoDB document.
fn get_query_filter(cond: &QueryCond) -> Document {
    let mut filter = Document::new();
    if let Some(value) = cond.invite_id {
        filter.insert("inviteId", value);
    }
    if let Some(value) = cond.unit_id {
        filter.insert("unitId", value);
    }
    if let Some(value) = cond.code_hash {
        filter.insert("codeHash", value);
    }
    if let Some(value) = cond.expired_before.as_ref() {
        filter.insert("expiredAt", doc! {"$lt": to_bson_time(value)});
    }
    filter
}

fn to_invite(item: Schema) -> UnitInvite {
    UnitInvite {
        invite_id: item.invite_id,
        unit_id: item.unit_id,
        code_hash: item.code_hash,
        created_at: from_bson_time(&item.created_at),
        expired_at: from_bson_time(&item.expired_at),
        created_by: item.created_by,
        max_uses: item.max_uses as u64,
        remaining_uses: item.remaining_uses as u64,
    }
}
