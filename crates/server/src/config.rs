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
    pub vk_api_base: String,
    pub vk_api_version: String,
    pub reset_after_secs_default: i64,
    pub max_in_flight: i64,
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
            vk_api_base: env::var("VK_API_BASE")
                .unwrap_or_else(|_| "https://api.vk.com/method".into()),
            vk_api_version: env::var("VK_API_VERSION").unwrap_or_else(|_| "5.199".into()),
            reset_after_secs_default: env::var("RESET_AFTER_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3600),
            max_in_flight: env::var("MAX_IN_FLIGHT_PER_MACHINE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(4),
        }
    }
}
