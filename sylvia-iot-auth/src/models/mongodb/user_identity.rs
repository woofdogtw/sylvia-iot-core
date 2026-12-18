use std::{error::Error as StdError, sync::Arc};

use async_trait::async_trait;
use futures::TryStreamExt;
use mongodb::{
    Database,
    bson::{DateTime, Document, doc},
};
use serde::{Deserialize, Serialize};

use super::super::user_identity::{QueryCond, UserIdentity, UserIdentityModel};
use super::{from_bson_time, to_bson_time};

/// Model instance.
pub struct Model {
    /// The associated database connection.
    conn: Arc<Database>,
}

/// MongoDB schema.
#[derive(Deserialize, Serialize)]
struct Schema {
    provider: String,
    subject: String,
    #[serde(rename = "userId")]
    user_id: String,
    email: String,
    #[serde(rename = "createdAt")]
    created_at: DateTime,
}

const COL_NAME: &'static str = "userIdentity";

impl Model {
    /// To create the model instance with a database connection.
    pub async fn new(conn: Arc<Database>) -> Result<Self, Box<dyn StdError>> {
        let model = Model { conn };
        model.init().await?;
        Ok(model)
    }
}

#[async_trait]
impl UserIdentityModel for Model {
    async fn init(&self) -> Result<(), Box<dyn StdError>> {
        let indexes = vec![
            doc! {
                "name": "provider_1_subject_1",
                "key": {"provider": 1, "subject": 1},
                "unique": true
            },
            doc! {
                "name": "userId_1_provider_1",
                "key": {"userId": 1, "provider": 1},
                "unique": true
            },
        ];
        let command = doc! {
            "createIndexes": COL_NAME,
            "indexes": indexes,
        };
        self.conn.run_command(command).await?;
        Ok(())
    }

    async fn list(&self, cond: &QueryCond) -> Result<Vec<UserIdentity>, Box<dyn StdError>> {
        let mut cursor = self
            .conn
            .collection::<Schema>(COL_NAME)
            .find(get_query_filter(cond))
            .sort(doc! {"provider": 1})
            .await?;
        let mut list = vec![];
        while let Some(item) = cursor.try_next().await? {
            list.push(to_identity(item));
        }
        Ok(list)
    }

    async fn get(
        &self,
        provider: &str,
        subject: &str,
    ) -> Result<Option<UserIdentity>, Box<dyn StdError>> {
        let mut cursor = self
            .conn
            .collection::<Schema>(COL_NAME)
            .find(doc! {"provider": provider, "subject": subject})
            .await?;
        if let Some(item) = cursor.try_next().await? {
            return Ok(Some(to_identity(item)));
        }
        Ok(None)
    }

    async fn add(&self, identity: &UserIdentity) -> Result<(), Box<dyn StdError>> {
        let item = Schema {
            provider: identity.provider.clone(),
            subject: identity.subject.clone(),
            user_id: identity.user_id.clone(),
            email: identity.email.clone(),
            created_at: to_bson_time(&identity.created_at),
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
}

/// Transforms query conditions to the MongoDB document.
fn get_query_filter(cond: &QueryCond) -> Document {
    let mut filter = Document::new();
    if let Some(value) = cond.provider {
        filter.insert("provider", value);
    }
    if let Some(value) = cond.subject {
        filter.insert("subject", value);
    }
    if let Some(value) = cond.user_id {
        filter.insert("userId", value);
    }
    filter
}

/// Transforms the item to the identity.
fn to_identity(item: Schema) -> UserIdentity {
    UserIdentity {
        provider: item.provider,
        subject: item.subject,
        user_id: item.user_id,
        email: item.email,
        created_at: from_bson_time(&item.created_at),
    }
}
