use std::sync::atomic::Ordering;

use mongodb::bson::doc;

use crate::models::Settings;
use crate::state::SharedState;

const SETTINGS_ID: &str = "global";
const DEFAULT_WORK_MODE: &str = "both";

pub fn normalize_work_mode(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "posts" | "post" => Some("posts"),
        "comments" | "comment" => Some("comments"),
        "both" | "all" => Some("both"),
        _ => None,
    }
}

pub async fn load_or_init(state: &SharedState) -> anyhow::Result<()> {
    let existing = state.settings.find_one(doc! { "_id": SETTINGS_ID }).await?;

    let settings = match existing {
        Some(settings) => settings,
        None => {
            let settings = Settings {
                id: SETTINGS_ID.to_string(),
                reset_after_secs: state.cfg.reset_after_secs_default,
                worker_running: Some(state.cfg.worker_autostart),
                work_mode: Some(DEFAULT_WORK_MODE.to_string()),
                content_shared_migrated: Some(true),
                updated_at: chrono::Utc::now().to_rfc3339(),
            };
            state.settings.insert_one(&settings).await?;
            settings
        }
    };

    state
        .reset_after_secs
        .store(settings.reset_after_secs, Ordering::Relaxed);

    let work_mode = settings
        .work_mode
        .as_deref()
        .and_then(normalize_work_mode)
        .unwrap_or(DEFAULT_WORK_MODE);
    *state.work_mode.write().unwrap() = work_mode.to_string();
    if settings.work_mode.as_deref() != Some(work_mode) {
        state
            .settings
            .update_one(
                doc! { "_id": SETTINGS_ID },
                doc! { "$set": { "work_mode": work_mode } },
            )
            .await?;
    }

    if settings.content_shared_migrated != Some(true) {
        // Content is now shared between accounts and is never reserved or
        // consumed by the claim engine. Free rows left reserved/used by the old
        // exclusive behaviour once.
        state
            .contents
            .update_many(
                doc! { "status": { "$in": ["used", "reserved"] } },
                doc! {
                    "$set": { "status": "available" },
                    "$unset": {
                        "reserved_by": "",
                        "reserved_at": "",
                        "assignment_id": "",
                        "used_at": ""
                    }
                },
            )
            .await?;
        state
            .settings
            .update_one(
                doc! { "_id": SETTINGS_ID },
                doc! { "$set": { "content_shared_migrated": true } },
            )
            .await?;
    }

    // The worker never resumes just because it was running before a restart.
    // Only an explicit WORKER_AUTOSTART=true starts it automatically.
    let autostart = state.cfg.worker_autostart;
    state.worker_running.store(autostart, Ordering::Relaxed);
    if settings.worker_running != Some(autostart) {
        state
            .settings
            .update_one(
                doc! { "_id": SETTINGS_ID },
                doc! { "$set": { "worker_running": autostart } },
            )
            .await?;
    }
    Ok(())
}

pub fn current_reset_secs(state: &SharedState) -> i64 {
    state.reset_after_secs.load(Ordering::Relaxed)
}

pub async fn update_reset_secs(state: &SharedState, reset_after_secs: i64) -> anyhow::Result<()> {
    let updated_at = chrono::Utc::now().to_rfc3339();
    state
        .settings
        .update_one(
            doc! { "_id": SETTINGS_ID },
            doc! { "$set": { "reset_after_secs": reset_after_secs, "updated_at": updated_at } },
        )
        .upsert(true)
        .await?;
    state
        .reset_after_secs
        .store(reset_after_secs, Ordering::Relaxed);
    Ok(())
}

pub async fn update_worker_running(state: &SharedState, running: bool) -> anyhow::Result<()> {
    let updated_at = chrono::Utc::now().to_rfc3339();
    state
        .settings
        .update_one(
            doc! { "_id": SETTINGS_ID },
            doc! { "$set": { "worker_running": running, "updated_at": updated_at } },
        )
        .upsert(true)
        .await?;
    state.worker_running.store(running, Ordering::Relaxed);
    if running {
        // Signals the worker that the first cycle after (re)start must not wait.
        state.worker_start_seq.fetch_add(1, Ordering::Relaxed);
    }
    tracing::info!(running, "server-side worker toggled");
    state.worker_notify.notify_waiters();
    Ok(())
}

pub fn worker_running(state: &SharedState) -> bool {
    state.worker_running.load(Ordering::Relaxed)
}

pub fn current_work_mode(state: &SharedState) -> String {
    state.work_mode.read().unwrap().clone()
}

pub async fn update_work_mode(state: &SharedState, mode: &str) -> anyhow::Result<String> {
    let mode = normalize_work_mode(mode).unwrap_or(DEFAULT_WORK_MODE);
    let updated_at = chrono::Utc::now().to_rfc3339();
    state
        .settings
        .update_one(
            doc! { "_id": SETTINGS_ID },
            doc! { "$set": { "work_mode": mode, "updated_at": updated_at } },
        )
        .upsert(true)
        .await?;
    *state.work_mode.write().unwrap() = mode.to_string();
    tracing::info!(mode, "worker work mode changed");
    state.worker_notify.notify_waiters();
    Ok(mode.to_string())
}
