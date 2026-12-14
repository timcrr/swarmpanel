use serde::{Deserialize, Serialize};

fn default_claim_kind() -> String {
    "post".to_string()
}

/// Everything the panel hands to an agent when it claims work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClaimResponse {
    pub assignment_id: String,
    pub link_id: String,
    pub url: String,
    #[serde(default = "default_claim_kind")]
    pub kind: String,
    #[serde(default)]
    pub method: Option<String>,
    pub content: ContentPayload,
}

/// The content an agent must post. Text is always present; an image is optional.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ContentPayload {
    Text {
        id: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<ImageAttachment>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        video: Option<VideoAttachment>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageAttachment {
    pub mime: String,
    #[serde(default)]
    pub filename: Option<String>,
    pub media_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoAttachment {
    pub mime: String,
    #[serde(default)]
    pub filename: Option<String>,
    pub media_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompleteRequest {
    #[serde(default)]
    pub result: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailRequest {
    pub error: String,
    #[serde(default)]
    pub retry: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportUrlsRequest {
    pub urls: Vec<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginResponse {
    pub token: String,
    pub username: String,
}
