use std::sync::atomic::Ordering;
use std::time::Duration;

use futures::TryStreamExt;
use mongodb::{
    bson::{doc, oid::ObjectId},
    options::ReturnDocument,
};
use swarm_shared::{ClaimResponse, ContentPayload, ImageAttachment, VideoAttachment};

use crate::auth::MachineAuth;
use crate::models::{Assignment, Content};
use crate::state::{AppState, SharedState};

fn now_string() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn preview(content: &Content) -> String {
    let text = content.text.clone().unwrap_or_default();
    if text.chars().count() > 80 {
        format!("{}…", text.chars().take(80).collect::<String>())
    } else {
        text
    }
}

fn content_kind(content: &Content) -> String {
    match (&content.storage_path, content.mime.as_deref()) {
        (Some(_), Some(mime)) if mime.starts_with("video/") => "text+video".to_string(),
        (Some(_), _) => "text+image".to_string(),
        _ => "text".to_string(),
    }
}

fn claim_payload(assignment: &Assignment, content: &Content) -> ClaimResponse {
    let is_video = content
        .mime
        .as_deref()
        .map(|mime| mime.starts_with("video/"))
        .unwrap_or(false);
    let media_url = format!("/api/agent/contents/{}/media", content.id.to_hex());
    let image = if is_video {
        None
    } else {
        content.storage_path.as_ref().map(|_| ImageAttachment {
            mime: content
                .mime
                .clone()
                .unwrap_or_else(|| "application/octet-stream".into()),
            filename: content.filename.clone(),
            media_url: media_url.clone(),
        })
    };
    let video = if is_video {
        content.storage_path.as_ref().map(|_| VideoAttachment {
            mime: content
                .mime
                .clone()
                .unwrap_or_else(|| "application/octet-stream".into()),
            filename: content.filename.clone(),
            media_url,
        })
    } else {
        None
    };

    let content_payload = ContentPayload::Text {
        id: content.id.to_hex(),
        text: content.text.clone().unwrap_or_default(),
        image,
        video,
    };

    ClaimResponse {
        assignment_id: assignment.id.to_hex(),
        link_id: assignment.link_id.to_hex(),
        url: assignment.link_url.clone(),
        method: None,
        content: content_payload,
    }
}

async fn release_items(
    state: &AppState,
    assignment: &Assignment,
    link_status: &str,
    content_status: &str,
) -> anyhow::Result<()> {
    state
        .links
        .update_one(
            doc! { "_id": assignment.link_id, "assignment_id": assignment.id },
            doc! {
                "$set": { "status": link_status },
                "$unset": { "reserved_by": "", "reserved_at": "", "assignment_id": "" }
            },
        )
        .await?;
    state
        .contents
        .update_one(
            doc! { "_id": assignment.content_id, "assignment_id": assignment.id },
            doc! {
                "$set": { "status": content_status },
                "$unset": { "reserved_by": "", "reserved_at": "", "assignment_id": "" }
            },
        )
        .await?;
    Ok(())
}

pub async fn expire_assignment(state: &AppState, assignment: &Assignment) -> anyhow::Result<()> {
    let result = state
        .assignments
        .update_one(
            doc! { "_id": assignment.id, "status": "in_progress" },
            doc! { "$set": { "status": "expired", "finished_at": now_string() } },
        )
        .await?;
    if result.modified_count == 0 {
        return Ok(());
    }

    release_items(state, assignment, "available", "available").await?;
    let remaining = state
        .assignments
        .count_documents(doc! {
            "machine_id": assignment.machine_id,
            "status": "in_progress"
        })
        .await?;
    if remaining == 0 {
        state
            .machines
            .update_one(
                doc! { "_id": assignment.machine_id, "status": { "$ne": "disabled" } },
                doc! {
                    "$set": { "status": "offline" },
                    "$unset": { "current_assignment_id": "" }
                },
            )
            .await?;
    }
    tracing::info!(assignment = %assignment.id, machine = %assignment.machine_name, "expired assignment lease");
    Ok(())
}

pub async fn claim(
    state: &AppState,
    machine: &MachineAuth,
) -> anyhow::Result<Option<ClaimResponse>> {
    let now_ms = now_millis();

    let expired: Vec<Assignment> = state
        .assignments
        .find(doc! {
            "machine_id": machine.machine_id,
            "status": "in_progress",
            "lease_expires_at": { "$lt": now_ms }
        })
        .await?
        .try_collect()
        .await?;
    for assignment in expired {
        expire_assignment(state, &assignment).await?;
    }

    let in_flight = state
        .assignments
        .count_documents(doc! {
            "machine_id": machine.machine_id,
            "status": "in_progress"
        })
        .await?;
    if in_flight as i64 >= state.cfg.max_in_flight.max(1) {
        return Ok(None);
    }

    let assignment_id = ObjectId::new();
    let now = now_string();

    let link = state
        .links
        .find_one_and_update(
            doc! { "status": "available" },
            doc! {
                "$set": {
                    "status": "reserved",
                    "reserved_by": machine.machine_id,
                    "reserved_at": now.clone(),
                    "assignment_id": assignment_id
                }
            },
        )
        .sort(doc! { "_id": 1 })
        .return_document(ReturnDocument::After)
        .await?;

    let Some(link) = link else {
        return Ok(None);
    };

    let content = state
        .contents
        .find_one_and_update(
            doc! { "status": "available" },
            doc! {
                "$set": {
                    "status": "reserved",
                    "reserved_by": machine.machine_id,
                    "reserved_at": now.clone(),
                    "assignment_id": assignment_id
                }
            },
        )
        .sort(doc! { "_id": 1 })
        .return_document(ReturnDocument::After)
        .await?;

    let Some(content) = content else {
        state
            .links
            .update_one(
                doc! { "_id": link.id, "assignment_id": assignment_id },
                doc! {
                    "$set": { "status": "available" },
                    "$unset": { "reserved_by": "", "reserved_at": "", "assignment_id": "" }
                },
            )
            .await?;
        return Ok(None);
    };

    let assignment = Assignment {
        id: assignment_id,
        machine_id: machine.machine_id,
        machine_name: machine.machine_name.clone(),
        link_id: link.id,
        link_url: link.url.clone(),
        content_id: content.id,
        content_kind: content_kind(&content),
        content_preview: preview(&content),
        status: "in_progress".to_string(),
        lease_expires_at: now_ms + state.cfg.lease_secs * 1000,
        result: None,
        error: None,
        created_at: now.clone(),
        finished_at: None,
    };

    if let Err(insert_error) = state.assignments.insert_one(&assignment).await {
        let _ = release_items(state, &assignment, "available", "available").await;
        return Err(insert_error.into());
    }

    state
        .machines
        .update_one(
            doc! { "_id": machine.machine_id },
            doc! {
                "$set": {
                    "status": "online",
                    "last_seen_at": now,
                    "current_assignment_id": assignment_id
                }
            },
        )
        .await?;

    Ok(Some(claim_payload(&assignment, &content)))
}

pub async fn complete(
    state: &AppState,
    machine_id: ObjectId,
    assignment_id: ObjectId,
    result: Option<serde_json::Value>,
) -> anyhow::Result<bool> {
    let Some(assignment) = state
        .assignments
        .find_one(doc! { "_id": assignment_id, "machine_id": machine_id })
        .await?
    else {
        return Ok(false);
    };

    let now = now_string();
    let now_ms = now_millis();
    let mut set = doc! { "status": "completed", "finished_at": now.clone() };
    if let Some(value) = result {
        set.insert("result", mongodb::bson::to_bson(&value)?);
    }

    let updated = state
        .assignments
        .update_one(
            doc! { "_id": assignment_id, "machine_id": machine_id, "status": "in_progress" },
            doc! { "$set": set },
        )
        .await?;

    if updated.modified_count == 0 {
        return Ok(true);
    }

    release_items(state, &assignment, "used", "used").await?;
    state
        .links
        .update_one(
            doc! { "_id": assignment.link_id, "status": "used" },
            doc! { "$set": { "used_at": now_ms } },
        )
        .await?;
    state
        .contents
        .update_one(
            doc! { "_id": assignment.content_id, "status": "used" },
            doc! { "$set": { "used_at": now_ms } },
        )
        .await?;
    state
        .machines
        .update_one(
            doc! { "_id": machine_id },
            doc! {
                "$inc": { "completed": 1 },
                "$set": { "status": "online", "last_seen_at": now },
                "$unset": { "current_assignment_id": "" }
            },
        )
        .await?;
    Ok(true)
}

pub async fn fail(
    state: &AppState,
    machine_id: ObjectId,
    assignment_id: ObjectId,
    error: String,
    retry: bool,
) -> anyhow::Result<bool> {
    let Some(assignment) = state
        .assignments
        .find_one(doc! { "_id": assignment_id, "machine_id": machine_id })
        .await?
    else {
        return Ok(false);
    };

    let now = now_string();
    let updated = state
        .assignments
        .update_one(
            doc! { "_id": assignment_id, "machine_id": machine_id, "status": "in_progress" },
            doc! { "$set": { "status": "failed", "error": error, "finished_at": now.clone() } },
        )
        .await?;

    if updated.modified_count == 0 {
        return Ok(true);
    }

    let failed_attempts = state
        .assignments
        .count_documents(doc! { "link_id": assignment.link_id, "status": "failed" })
        .await?;
    let link_status = if retry && failed_attempts < 3 {
        "available"
    } else {
        "dead"
    };
    release_items(state, &assignment, link_status, "available").await?;
    state
        .machines
        .update_one(
            doc! { "_id": machine_id },
            doc! {
                "$inc": { "failed": 1 },
                "$set": { "status": "online", "last_seen_at": now },
                "$unset": { "current_assignment_id": "" }
            },
        )
        .await?;
    Ok(true)
}

pub async fn release(
    state: &AppState,
    machine_id: ObjectId,
    assignment_id: ObjectId,
) -> anyhow::Result<bool> {
    let Some(assignment) = state
        .assignments
        .find_one(doc! { "_id": assignment_id, "machine_id": machine_id })
        .await?
    else {
        return Ok(false);
    };

    let updated = state
        .assignments
        .update_one(
            doc! { "_id": assignment_id, "machine_id": machine_id, "status": "in_progress" },
            doc! { "$set": { "status": "cancelled", "finished_at": now_string() } },
        )
        .await?;

    if updated.modified_count == 0 {
        return Ok(true);
    }

    release_items(state, &assignment, "available", "available").await?;
    state
        .machines
        .update_one(
            doc! { "_id": machine_id },
            doc! { "$unset": { "current_assignment_id": "" } },
        )
        .await?;
    Ok(true)
}

pub fn spawn_reaper(state: SharedState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(10));
        loop {
            ticker.tick().await;
            if let Err(error) = reap_once(&state).await {
                tracing::error!(error = %error, "reaper failed");
            }
        }
    });
}

async fn reap_once(state: &AppState) -> anyhow::Result<()> {
    let expired: Vec<Assignment> = state
        .assignments
        .find(doc! {
            "status": "in_progress",
            "lease_expires_at": { "$lt": now_millis() }
        })
        .await?
        .try_collect()
        .await?;

    for assignment in expired {
        expire_assignment(state, &assignment).await?;
    }

    reset_used_items(state).await?;
    crate::tokens::expire(state).await?;
    Ok(())
}

async fn reset_used_items(state: &AppState) -> anyhow::Result<()> {
    let reset_after_secs = state.reset_after_secs.load(Ordering::Relaxed);
    if reset_after_secs <= 0 {
        return Ok(());
    }

    let cutoff = now_millis() - reset_after_secs * 1000;
    let filter = doc! { "status": "used", "used_at": { "$lt": cutoff } };
    let update = doc! {
        "$set": { "status": "available" },
        "$unset": { "reserved_by": "", "reserved_at": "", "assignment_id": "", "used_at": "" }
    };

    let links = state
        .links
        .update_many(filter.clone(), update.clone())
        .await?;
    let contents = state.contents.update_many(filter, update).await?;

    if links.modified_count + contents.modified_count > 0 {
        tracing::info!(
            links = links.modified_count,
            contents = contents.modified_count,
            "reset used items back to available"
        );
    }
    Ok(())
}
