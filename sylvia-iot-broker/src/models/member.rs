//! Traits and structs for account snapshots of unit members.

use std::error::Error as StdError;

use async_trait::async_trait;
use jiff::Timestamp;

/// The item content.
#[derive(Debug, PartialEq)]
pub struct Member {
    pub user_id: String,
    pub account: String,
    pub name: String,
    pub modified_at: Timestamp,
}

/// Model operations.
#[async_trait]
pub trait MemberModel: Sync {
    /// To create and initialize the table/collection.
    async fn init(&self) -> Result<(), Box<dyn StdError>>;

    /// To get items of the users. Users without items are skipped.
    async fn list(&self, user_ids: &[String]) -> Result<Vec<Member>, Box<dyn StdError>>;

    /// To get the item of the user.
    async fn get(&self, user_id: &str) -> Result<Option<Member>, Box<dyn StdError>>;

    /// To add the item or replace the item of the same user.
    async fn upsert(&self, member: &Member) -> Result<(), Box<dyn StdError>>;

    /// To delete the item of the user.
    async fn del(&self, user_id: &str) -> Result<(), Box<dyn StdError>>;
}
