use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Deserialize)]
pub struct UnitIdPath {
    pub unit_id: String,
}

#[derive(Deserialize)]
pub struct UserIdPath {
    pub user_id: String,
}

#[derive(Deserialize)]
pub struct PostUnitBody {
    pub data: PostUnitData,
}

#[derive(Deserialize)]
pub struct PostUnitData {
    pub code: String,
    #[serde(rename = "ownerId")]
    pub owner_id: Option<String>,
    pub name: Option<String>,
    pub info: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
pub struct GetUnitCountQuery {
    pub owner: Option<String>,
    pub member: Option<String>,
    pub contains: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct GetUnitListQuery {
    pub owner: Option<String>,
    pub member: Option<String>,
    pub contains: Option<String>,
    pub offset: Option<u64>,
    pub limit: Option<u64>,
    pub sort: Option<String>,
    pub format: Option<ListFormat>,
}

#[derive(Deserialize)]
pub struct PatchUnitBody {
    pub data: PatchUnitData,
}

#[derive(Deserialize)]
pub struct PatchUnitData {
    #[serde(rename = "ownerId")]
    pub owner_id: Option<String>,
    #[serde(rename = "memberIds")]
    pub member_ids: Option<Vec<String>>,
    pub name: Option<String>,
    pub info: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
pub struct InviteIdPath {
    pub unit_id: String,
    pub invite_id: String,
}

#[derive(Deserialize)]
pub struct MemberIdPath {
    pub unit_id: String,
    pub user_id: String,
}

#[derive(Default, Deserialize)]
pub struct PostUnitInviteBody {
    #[serde(default)]
    pub data: PostUnitInviteData,
}

#[derive(Default, Deserialize)]
pub struct PostUnitInviteData {
    /// Seconds until the invitation expires.
    #[serde(rename = "expiresIn")]
    pub expires_in: Option<u64>,
    #[serde(rename = "maxUses")]
    pub max_uses: Option<u64>,
}

#[derive(Deserialize)]
pub struct PostUnitJoinBody {
    pub data: PostUnitJoinData,
}

#[derive(Deserialize)]
pub struct PostUnitJoinData {
    pub code: String,
}

#[derive(Clone, Deserialize, PartialEq)]
pub enum ListFormat {
    #[serde(rename = "array")]
    Array,
    #[serde(rename = "data")]
    Data,
}
