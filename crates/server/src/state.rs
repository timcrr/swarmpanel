use std::sync::{
    atomic::{AtomicBool, AtomicI64, AtomicU64},
    Arc,
};

use mongodb::{bson::doc, Database};

use crate::config::Config;
use crate::models::{
    Assignment, Content, JoinRequest, Link, LinkGroup, Machine, RevokedToken, Settings,
    DEFAULT_LINK_GROUP, DEFAULT_LINK_KIND,
};

pub struct AppState {
    pub cfg: Config,
    pub links: mongodb::Collection<Link>,
    pub link_groups: mongodb::Collection<LinkGroup>,
    pub contents: mongodb::Collection<Content>,
    pub machines: mongodb::Collection<Machine>,
    pub assignments: mongodb::Collection<Assignment>,
    pub join_requests: mongodb::Collection<JoinRequest>,
    pub settings: mongodb::Collection<Settings>,
    pub revoked_tokens: mongodb::Collection<RevokedToken>,
    pub reset_after_secs: AtomicI64,
    pub worker_running: AtomicBool,
    pub work_mode: std::sync::RwLock<String>,
    pub worker_start_seq: AtomicU64,
    pub worker_notify: tokio::sync::Notify,
}

pub type SharedState = Arc<AppState>;

impl AppState {
    pub fn new(cfg: Config, db: Database) -> Self {
        Self {
            links: db.collection("links"),
            link_groups: db.collection("link_groups"),
            contents: db.collection("contents"),
            machines: db.collection("machines"),
            assignments: db.collection("assignments"),
            join_requests: db.collection("join_requests"),
            settings: db.collection("settings"),
            revoked_tokens: db.collection("revoked_tokens"),
            reset_after_secs: AtomicI64::new(0),
            worker_running: AtomicBool::new(cfg.worker_autostart),
            work_mode: std::sync::RwLock::new("both".to_string()),
            worker_start_seq: AtomicU64::new(0),
            worker_notify: tokio::sync::Notify::new(),
            cfg,
        }
    }
}

pub async fn init_indexes(state: &AppState) -> anyhow::Result<()> {
    use mongodb::{options::IndexOptions, IndexModel};

    let unique = |keys: mongodb::bson::Document| {
        IndexModel::builder()
            .keys(keys)
            .options(IndexOptions::builder().unique(true).build())
            .build()
    };

    // The same wall may be used in both pools (post and comment), so the URL
    // is unique only within its kind.
    let _ = state.links.drop_index("url_1").await;
    state
        .links
        .create_index(unique(doc! { "url": 1, "kind": 1 }))
        .await?;
    state
        .links
        .create_index(IndexModel::builder().keys(doc! { "status": 1 }).build())
        .await?;
    state
        .links
        .create_index(IndexModel::builder().keys(doc! { "group": 1 }).build())
        .await?;
    state
        .links
        .create_index(IndexModel::builder().keys(doc! { "kind": 1 }).build())
        .await?;
    state
        .link_groups
        .create_index(IndexModel::builder().keys(doc! { "active": 1 }).build())
        .await?;

    // Existing links predate link groups: put them into the default group and
    // make sure that group exists and is enabled.
    state
        .links
        .update_many(
            doc! { "group": { "$exists": false } },
            doc! { "$set": { "group": DEFAULT_LINK_GROUP } },
        )
        .await?;
    state
        .links
        .update_many(
            doc! { "kind": { "$exists": false } },
            doc! { "$set": { "kind": DEFAULT_LINK_KIND } },
        )
        .await?;
    state
        .assignments
        .update_many(
            doc! { "link_kind": { "$exists": false } },
            doc! { "$set": { "link_kind": DEFAULT_LINK_KIND } },
        )
        .await?;
    state
        .link_groups
        .update_one(
            doc! { "_id": DEFAULT_LINK_GROUP },
            doc! {
                "$setOnInsert": {
                    "active": true,
                    "created_at": chrono::Utc::now().to_rfc3339()
                }
            },
        )
        .upsert(true)
        .await?;

    state
        .contents
        .create_index(IndexModel::builder().keys(doc! { "status": 1 }).build())
        .await?;
    state
        .contents
        .create_index(unique(doc! { "hash": 1 }))
        .await?;

    // VK tokens are stored in plaintext and are unique per account. Sparse so
    // accounts whose token expired and was cleared do not collide on null.
    let _ = state.machines.drop_index("token_hash_1").await;
    state
        .machines
        .create_index(
            IndexModel::builder()
                .keys(doc! { "access_token": 1 })
                .options(IndexOptions::builder().unique(true).sparse(true).build())
                .build(),
        )
        .await?;

    // Older versions allowed only one active assignment per machine.
    let _ = state
        .assignments
        .drop_index("one_active_assignment_per_machine")
        .await;
    state
        .assignments
        .create_index(
            IndexModel::builder()
                .keys(doc! { "machine_id": 1, "status": 1 })
                .build(),
        )
        .await?;
    state
        .assignments
        .create_index(
            IndexModel::builder()
                .keys(doc! { "status": 1, "lease_expires_at": 1 })
                .build(),
        )
        .await?;
    state
        .assignments
        .create_index(
            IndexModel::builder()
                .keys(doc! { "created_at": -1 })
                .build(),
        )
        .await?;

    state
        .join_requests
        .create_index(
            IndexModel::builder()
                .keys(doc! { "status": 1, "created_at": 1 })
                .build(),
        )
        .await?;
    state
        .join_requests
        .create_index(
            IndexModel::builder()
                .keys(doc! { "machine_id": 1, "group_id": 1, "status": 1 })
                .build(),
        )
        .await?;

    state
        .revoked_tokens
        .create_index(unique(doc! { "token_hash": 1 }))
        .await?;
    state
        .revoked_tokens
        .create_index(
            IndexModel::builder()
                .keys(doc! { "expires_at": 1 })
                .options(
                    IndexOptions::builder()
                        .expire_after(std::time::Duration::from_secs(0))
                        .build(),
                )
                .build(),
        )
        .await?;

    Ok(())
}
