//! Traits and structs for external identities of users.

use std::error::Error as StdError;

use async_trait::async_trait;
use jiff::Timestamp;

/// The item content.
#[derive(Debug, PartialEq)]
pub struct UserIdentity {
    /// The provider ID.
    pub provider: String,
    /// The `sub` claim of the provider.
    pub subject: String,
    pub user_id: String,
    /// The verified email when binding.
    pub email: String,
    pub created_at: Timestamp,
}

/// The query condition to get item(s).
#[derive(Default)]
pub struct QueryCond<'a> {
    pub provider: Option<&'a str>,
    pub subject: Option<&'a str>,
    pub user_id: Option<&'a str>,
}

/// Model operations.
#[async_trait]
pub trait UserIdentityModel: Sync {
    /// To create and initialize the table/collection.
    async fn init(&self) -> Result<(), Box<dyn StdError>>;

    /// To get item list sorted by the provider ID.
    async fn list(&self, cond: &QueryCond) -> Result<Vec<UserIdentity>, Box<dyn StdError>>;

    /// To get an item.
    async fn get(
        &self,
        provider: &str,
        subject: &str,
    ) -> Result<Option<UserIdentity>, Box<dyn StdError>>;

    /// To add an item.
    async fn add(&self, identity: &UserIdentity) -> Result<(), Box<dyn StdError>>;

    /// To delete one or more items.
    async fn del(&self, cond: &QueryCond) -> Result<(), Box<dyn StdError>>;
}
