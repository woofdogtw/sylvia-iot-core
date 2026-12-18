//! Traits and structs for OpenID Connect login states.

use std::error::Error as StdError;

use async_trait::async_trait;
use jiff::Timestamp;

/// The item content.
#[derive(Debug, PartialEq)]
pub struct OidcState {
    /// The `state` parameter sent to the provider.
    pub state_id: String,
    pub expires_at: Timestamp,
    /// The provider ID.
    pub provider: String,
    pub nonce: String,
    /// The PKCE code verifier.
    pub code_verifier: String,
    /// The login state (the authorization request) to continue after the callback.
    pub login_state: String,
}

/// Model operations.
#[async_trait]
pub trait OidcStateModel: Sync {
    /// To create and initialize the table/collection.
    async fn init(&self) -> Result<(), Box<dyn StdError>>;

    /// To get an item.
    async fn get(&self, state_id: &str) -> Result<Option<OidcState>, Box<dyn StdError>>;

    /// To add an item.
    async fn add(&self, state: &OidcState) -> Result<(), Box<dyn StdError>>;

    /// To delete an item.
    async fn del(&self, state_id: &str) -> Result<(), Box<dyn StdError>>;
}

/// The expiration time of the state in seconds.
pub const EXPIRES: i64 = 600;
