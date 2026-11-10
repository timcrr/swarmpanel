use serde::Deserialize;
use serde_json::Value;

use crate::config::Config;

#[derive(Debug, Clone, Deserialize)]
pub struct VkUser {
    pub id: i64,
    #[serde(default)]
    pub first_name: Option<String>,
    #[serde(default)]
    pub last_name: Option<String>,
    #[serde(default)]
    pub screen_name: Option<String>,
}

impl VkUser {
    pub fn display_name(&self) -> String {
        let full = format!(
            "{} {}",
            self.first_name.clone().unwrap_or_default(),
            self.last_name.clone().unwrap_or_default()
        )
        .trim()
        .to_string();
        if !full.is_empty() {
            full
        } else if let Some(screen_name) = &self.screen_name {
            format!("@{screen_name}")
        } else {
            format!("vk-{}", self.id)
        }
    }
}

fn vk_error(json: &Value) -> Option<String> {
    let error = json.get("error")?;
    let code = error
        .get("error_code")
        .and_then(|v| v.as_i64())
        .unwrap_or_default();
    let message = error
        .get("error_msg")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown VK error");
    Some(format!("Ошибка VK API {code}: {message}"))
}

/// Validate an access token and fetch the owning VK profile.
pub async fn whoami(cfg: &Config, access_token: &str) -> Result<VkUser, String> {
    let client = reqwest::Client::new();
    let response = client
        .get(format!(
            "{}/users.get",
            cfg.vk_api_base.trim_end_matches('/')
        ))
        .query(&[
            ("access_token", access_token),
            ("v", cfg.vk_api_version.as_str()),
        ])
        .send()
        .await
        .map_err(|e| format!("не удалось подключиться к VK API: {e}"))?;

    let json: Value = response
        .json()
        .await
        .map_err(|e| format!("некорректный ответ VK: {e}"))?;

    if let Some(error) = vk_error(&json) {
        return Err(error);
    }

    let user = json
        .get("response")
        .and_then(|v| v.get(0))
        .ok_or_else(|| "VK не вернул профиль для этого токена".to_string())?;

    serde_json::from_value(user.clone()).map_err(|e| format!("некорректный профиль VK: {e}"))
}
