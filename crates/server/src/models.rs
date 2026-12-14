use mongodb::bson::oid::ObjectId;
use serde::{Deserialize, Serialize};

pub const DEFAULT_LINK_GROUP: &str = "Основная";
pub const DEFAULT_LINK_KIND: &str = "post";

fn default_link_group() -> String {
    DEFAULT_LINK_GROUP.to_string()
}

fn default_link_kind() -> String {
    DEFAULT_LINK_KIND.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub url: String,
    #[serde(default = "default_link_group")]
    pub group: String,
    #[serde(default = "default_link_kind")]
    pub kind: String,
    pub status: String,
    #[serde(default)]
    pub reserved_by: Option<ObjectId>,
    #[serde(default)]
    pub reserved_at: Option<String>,
    #[serde(default)]
    pub assignment_id: Option<ObjectId>,
    #[serde(default)]
    pub used_at: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkGroup {
    #[serde(rename = "_id")]
    pub name: String,
    pub active: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Content {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub kind: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub mime: Option<String>,
    #[serde(default)]
    pub storage_path: Option<String>,
    #[serde(default)]
    pub hash: Option<String>,
    pub status: String,
    #[serde(default)]
    pub reserved_by: Option<ObjectId>,
    #[serde(default)]
    pub reserved_at: Option<String>,
    #[serde(default)]
    pub assignment_id: Option<ObjectId>,
    #[serde(default)]
    pub used_at: Option<i64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RevokedToken {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub token_hash: String,
    pub expires_at: mongodb::bson::DateTime,
    pub revoked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(rename = "_id")]
    pub id: String,
    pub reset_after_secs: i64,
    #[serde(default)]
    pub worker_running: Option<bool>,
    #[serde(default)]
    pub work_mode: Option<String>,
    #[serde(default)]
    pub content_shared_migrated: Option<bool>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Machine {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub name: String,
    /// VK access token in plaintext, used by the server-side worker. Cleared
    /// when `token_expires_at` passes. Never serialized to API clients.
    #[serde(default)]
    pub access_token: Option<String>,
    /// When the token stops being usable. Missing on legacy records.
    #[serde(default)]
    pub token_expires_at: Option<mongodb::bson::DateTime>,
    pub status: String,
    #[serde(default)]
    pub vk_user_id: Option<i64>,
    #[serde(default)]
    pub screen_name: Option<String>,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    /// Day in GMT+3 (`YYYY-MM-DD`) and successful posts on that day. Kept
    /// separately from assignment history so clearing history cannot reset the
    /// daily limit.
    #[serde(default)]
    pub daily_day: Option<String>,
    #[serde(default)]
    pub daily_completed: i64,
    /// Content IDs recently used by this machine (oldest first, capped at 50).
    /// Kept on the account so clearing assignment history does not reset the
    /// content rotation.
    #[serde(default)]
    pub recent_content_ids: Vec<ObjectId>,
    #[serde(default)]
    pub current_assignment_id: Option<ObjectId>,
    #[serde(default)]
    pub completed: i64,
    #[serde(default)]
    pub failed: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Assignment {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub machine_id: ObjectId,
    pub machine_name: String,
    pub link_id: ObjectId,
    pub link_url: String,
    #[serde(default = "default_link_kind")]
    pub link_kind: String,
    pub content_id: ObjectId,
    pub content_kind: String,
    pub content_preview: String,
    pub status: String,
    pub lease_expires_at: i64,
    #[serde(default)]
    pub result: Option<serde_json::Value>,
    /// Public URL of the published post (VK wall link), when known.
    #[serde(default)]
    pub post_url: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    pub created_at: String,
    #[serde(default)]
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JoinRequest {
    #[serde(rename = "_id")]
    pub id: ObjectId,
    pub machine_id: ObjectId,
    pub machine_name: String,
    pub group_id: i64,
    pub group_url: String,
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
    /// Whether the browser worker actually clicked the join button (false if
    /// the page already showed "Вы подписаны").
    #[serde(default)]
    pub joined: Option<bool>,
    pub created_at: String,
    pub updated_at: String,
}
