use std::env;

#[derive(Clone, Debug)]
pub struct Config {
    pub bind: String,
    pub mongo_uri: String,
    pub mongo_db: String,
    pub admin_username: String,
    pub admin_password: String,
    pub jwt_secret: String,
    pub upload_dir: String,
    pub lease_secs: i64,
    pub web_dir: String,
    pub reset_after_secs_default: i64,
    pub max_in_flight: i64,
    pub vk_api_base: String,
    pub vk_api_version: String,
    pub request_timeout_secs: u64,
    pub upload_timeout_secs: u64,
    pub upload_retries: usize,
    pub vk_force_ipv4: bool,
    pub worker_autostart: bool,
    pub worker_tick_secs: u64,
    pub worker_min_delay_secs: u64,
    pub worker_max_delay_secs: u64,
    pub worker_max_concurrent: usize,
    pub max_upload_mb: usize,
    pub default_token_ttl_secs: i64,
    pub daily_post_limit: i64,
    pub join_post_min_delay_secs: u64,
    pub join_post_max_delay_secs: u64,
    pub join_browser_timeout_secs: u64,
    pub group_post_require_permission: bool,
    pub leave_group_after_post: bool,
    pub comment_verify_delay_secs: u64,
}

impl Config {
    pub fn from_env() -> Self {
        let _ = dotenvy::dotenv();

        let raw_uri = env::var("MONGO_URI").unwrap_or_else(|_| "mongodb://localhost:27017".into());
        let mongo_uri =
            if raw_uri.starts_with("mongodb://") || raw_uri.starts_with("mongodb+srv://") {
                raw_uri
            } else {
                let user = env::var("MONGO_USER").unwrap_or_default();
                let pass = env::var("MONGO_PASSWORD").unwrap_or_default();
                if user.is_empty() {
                    format!("mongodb://{raw_uri}")
                } else {
                    format!("mongodb://{user}:{pass}@{raw_uri}/?authSource=admin")
                }
            };

        Self {
            bind: env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".into()),
            mongo_uri,
            mongo_db: env::var("MONGO_DB").unwrap_or_else(|_| "swarmpanel".into()),
            admin_username: env::var("ADMIN_USERNAME").unwrap_or_else(|_| "admin".into()),
            admin_password: env::var("ADMIN_PASSWORD").unwrap_or_else(|_| "secureadmin".into()),
            jwt_secret: env::var("JWT_SECRET").unwrap_or_else(|_| "dev-secret-change-me".into()),
            upload_dir: env::var("UPLOAD_DIR").unwrap_or_else(|_| "data/uploads".into()),
            lease_secs: env::var("CLAIM_LEASE_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(120),
            web_dir: env::var("WEB_DIR").unwrap_or_else(|_| "web/build".into()),
            reset_after_secs_default: env::var("RESET_AFTER_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3600),
            max_in_flight: env::var("MAX_IN_FLIGHT_PER_MACHINE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4),
            vk_api_base: env::var("VK_API_BASE")
                .unwrap_or_else(|_| "https://api.vk.com/method".into()),
            vk_api_version: env::var("VK_API_VERSION").unwrap_or_else(|_| "5.199".into()),
            request_timeout_secs: env::var("REQUEST_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            upload_timeout_secs: env::var("UPLOAD_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(900),
            upload_retries: env::var("UPLOAD_RETRIES")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(3)
                .clamp(1, 10),
            vk_force_ipv4: env::var("VK_FORCE_IPV4")
                .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
                .unwrap_or(false),
            worker_autostart: env::var("WORKER_AUTOSTART")
                .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
                .unwrap_or(false),
            worker_tick_secs: env::var("WORKER_TICK_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10),
            worker_min_delay_secs: env::var("WORKER_MIN_DELAY_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            worker_max_delay_secs: env::var("WORKER_MAX_DELAY_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(180),
            worker_max_concurrent: env::var("WORKER_MAX_CONCURRENT")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .max(1),
            max_upload_mb: env::var("MAX_UPLOAD_MB")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(512)
                .max(1),
            default_token_ttl_secs: env::var("DEFAULT_TOKEN_TTL_SECS")
                .ok()
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(86_400)
                .max(0),
            daily_post_limit: env::var("DAILY_POST_LIMIT")
                .ok()
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(20)
                .max(0),
            join_post_min_delay_secs: env::var("JOIN_POST_MIN_DELAY_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(20),
            join_post_max_delay_secs: env::var("JOIN_POST_MAX_DELAY_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            join_browser_timeout_secs: env::var("JOIN_BROWSER_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(300),
            group_post_require_permission: env::var("GROUP_POST_REQUIRE_PERMISSION")
                .map(|value| {
                    matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "1" | "true" | "yes"
                    )
                })
                .unwrap_or(false),
            leave_group_after_post: env::var("LEAVE_GROUP_AFTER_POST")
                .map(|value| {
                    !matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "0" | "false" | "no"
                    )
                })
                .unwrap_or(true),
            comment_verify_delay_secs: env::var("COMMENT_VERIFY_DELAY_SECS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(20),
        }
    }
}
