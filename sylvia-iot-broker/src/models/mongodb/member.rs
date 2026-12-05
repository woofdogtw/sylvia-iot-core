use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use mongodb::{
    Database,
    bson::{DateTime, doc},
};
use serde::{Deserialize, Serialize};

use super::super::member::{Member, MemberModel};
use super::{from_bson_time, to_bson_time};

/// Model instance.
pub struct Model {
    /// The associated database connection.
    conn: Arc<Database>,
}

/// MongoDB schema.
#[derive(Deserialize, Serialize)]
struct Schema {
    #[serde(rename = "userId")]
    user_id: String,
    account: String,
    name: String,
    #[serde(rename = "modifiedAt")]
    modified_at: DateTime,
}

const COL_NAME: &'static str = "member";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<Database>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl MemberModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let indexes = vec![doc! {"name": "userId_1", "key": {"userId": 1}, "unique": true}];
        let command = doc! {
            "createIndexes": COL_NAME,
            "indexes": indexes,
        };
        self.conn.run_command(command).await?;
        Ok(())
    }

    async fn list(&self, user_ids: &[String]) -> Result<Vec<Member>, Box<dyn StdError>> {
        let mut cursor = self
            .conn
            .collection::<Schema>(COL_NAME)
            .find(doc! {"userId": {"$in": user_ids}})
            .await?;
        let mut list = vec![];
        while let Some(item) = cursor.try_next().await? {
            list.push(to_member(item));
        }
        Ok(list)
    }

    async fn get(&self, user_id: &str) -> Result<Option<Member>, Box<dyn StdError>> {
        let mut cursor = self
            .conn
            .collection::<Schema>(COL_NAME)
            .find(doc! {"userId": user_id})
            .await?;
        match cursor.try_next().await? {
            None => Ok(None),
            Some(item) => Ok(Some(to_member(item))),
        }
    }

    async fn upsert(&self, member: &Member) -> Result<(), Box<dyn StdError>> {
        let update = doc! {
            "$set": {
                "account": member.account.as_str(),
                "name": member.name.as_str(),
                "modifiedAt": to_bson_time(&member.modified_at),
            }
        };
        self.conn
            .collection::<Schema>(COL_NAME)
            .update_one(doc! {"userId": member.user_id.as_str()}, update)
            .upsert(true)
            .await?;
        Ok(())
    }

    async fn del(&self, user_id: &str) -> Result<(), Box<dyn StdError>> {
        self.conn
            .collection::<Schema>(COL_NAME)
            .delete_many(doc! {"userId": user_id})
            .await?;
        Ok(())
    }
}

fn to_member(item: Schema) -> Member {
    Member {
        user_id: item.user_id,
        account: item.account,
        name: item.name,
        modified_at: from_bson_time(&item.modified_at),
    }
}
