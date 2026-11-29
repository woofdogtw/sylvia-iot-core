//! Traits and structs for unit invitations.

use std::error::Error as StdError;

use async_trait::async_trait;
use jiff::Timestamp;

/// The item content.
#[derive(Debug, PartialEq)]
pub struct UnitInvite {
    pub invite_id: String,
    pub unit_id: String,
    /// The SHA-256 hex string of the invitation code.
    pub code_hash: String,
    pub created_at: Timestamp,
    pub expired_at: Timestamp,
    /// The user who creates the invitation.
    pub created_by: String,
    pub max_uses: u64,
    pub remaining_uses: u64,
}

/// The query condition to get or delete item(s).
#[derive(Default)]
pub struct QueryCond<'a> {
    pub invite_id: Option<&'a str>,
    pub unit_id: Option<&'a str>,
    pub code_hash: Option<&'a str>,
    /// To get items that are expired before the time.
    pub expired_before: Option<Timestamp>,
}

/// Model operations.
#[async_trait]
pub trait UnitInviteModel: Sync {
    /// To create and initialize the table/collection.
    async fn init(&self) -> Result<(), Box<dyn StdError>>;

    /// To get all invitations of the unit in the creation order.
    async fn list(&self, unit_id: &str) -> Result<Vec<UnitInvite>, Box<dyn StdError>>;

    /// To get an item.
    async fn get(&self, cond: &QueryCond) -> Result<Option<UnitInvite>, Box<dyn StdError>>;

    /// To add an item.
    async fn add(&self, invite: &UnitInvite) -> Result<(), Box<dyn StdError>>;

    /// To delete one or more items.
    async fn del(&self, cond: &QueryCond) -> Result<(), Box<dyn StdError>>;

    /// To use the invitation once. Returns `false` if the invitation does not exist, is expired at
    /// `now` or has no remaining uses.
    async fn use_once(&self, invite_id: &str, now: Timestamp) -> Result<bool, Box<dyn StdError>>;
}
