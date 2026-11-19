use std::sync::atomic::Ordering;

use mongodb::bson::doc;

use crate::models::Settings;
use crate::state::SharedState;

const SETTINGS_ID: &str = "global";

pub async fn load_or_init(state: &SharedState) -> anyhow::Result<()> {
    let existing = state.settings.find_one(doc! { "_id": SETTINGS_ID }).await?;

    let settings = match existing {
        Some(settings) => settings,
        None => {
            let settings = Settings {
                id: SETTINGS_ID.to_string(),
                reset_after_secs: state.cfg.reset_after_secs_default,
                worker_running: Some(state.cfg.worker_enabled),
                updated_at: chrono::Utc::now().to_rfc3339(),
            };
            state.settings.insert_one(&settings).await?;
            settings
        }
    };

    state
        .reset_after_secs
        .store(settings.reset_after_secs, Ordering::Relaxed);
    state.worker_running.store(
        settings.worker_running.unwrap_or(state.cfg.worker_enabled),
        Ordering::Relaxed,
    );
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
    state.worker_notify.notify_waiters();
    Ok(())
}

pub fn worker_running(state: &SharedState) -> bool {
    state.worker_running.load(Ordering::Relaxed)
}
