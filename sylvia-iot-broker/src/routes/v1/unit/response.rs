use serde::Serialize;
use serde_json::{Map, Value};

#[derive(Serialize)]
pub struct PostUnit {
    pub data: PostUnitData,
}

#[derive(Serialize)]
pub struct PostUnitData {
    #[serde(rename = "unitId")]
    pub unit_id: String,
}

#[derive(Serialize)]
pub struct GetUnitCount {
    pub data: GetCountData,
}

#[derive(Serialize)]
pub struct GetCountData {
    pub count: u64,
}

#[derive(Serialize)]
pub struct GetUnitList {
    pub data: Vec<GetUnitData>,
}

#[derive(Serialize)]
pub struct GetUnit {
    pub data: GetUnitDetail,
}

#[derive(Serialize)]
pub struct GetUnitData {
    #[serde(rename = "unitId")]
    pub unit_id: String,
    pub code: String,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    #[serde(rename = "modifiedAt")]
    pub modified_at: String,
    #[serde(rename = "ownerId")]
    pub owner_id: String,
    #[serde(rename = "memberIds")]
    pub member_ids: Vec<String>,
    pub name: String,
    pub info: Map<String, Value>,
}

#[derive(Serialize)]
pub struct GetUnitDetail {
    #[serde(flatten)]
    pub unit: GetUnitData,
    pub members: Vec<GetUnitMember>,
}

#[derive(Serialize)]
pub struct GetUnitMember {
    #[serde(rename = "userId")]
    pub user_id: String,
    pub account: Option<String>,
    pub name: Option<String>,
}

#[derive(Serialize)]
pub struct PostUnitInvite {
    pub data: PostUnitInviteData,
}

#[derive(Serialize)]
pub struct PostUnitInviteData {
    #[serde(rename = "inviteId")]
    pub invite_id: String,
    pub code: String,
    #[serde(rename = "expiredAt")]
    pub expired_at: String,
}

#[derive(Serialize)]
pub struct GetUnitInviteList {
    pub data: Vec<GetUnitInviteData>,
}

#[derive(Serialize)]
pub struct GetUnitInviteData {
    #[serde(rename = "inviteId")]
    pub invite_id: String,
    #[serde(rename = "createdAt")]
    pub created_at: String,
    #[serde(rename = "expiredAt")]
    pub expired_at: String,
    #[serde(rename = "createdBy")]
    pub created_by: String,
    #[serde(rename = "maxUses")]
    pub max_uses: u64,
    #[serde(rename = "remainingUses")]
    pub remaining_uses: u64,
}

#[derive(Serialize)]
pub struct PostUnitJoin {
    pub data: PostUnitJoinData,
}

#[derive(Serialize)]
pub struct PostUnitJoinData {
    #[serde(rename = "unitId")]
    pub unit_id: String,
}
