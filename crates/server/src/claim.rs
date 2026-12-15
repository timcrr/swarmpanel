use std::sync::atomic::Ordering;
use std::time::Duration;

use futures::TryStreamExt;
use mongodb::{
    bson::{doc, oid::ObjectId},
    options::ReturnDocument,
};
use swarm_shared::{ClaimResponse, ContentPayload, ImageAttachment, VideoAttachment};

use crate::auth::MachineAuth;
use crate::models::{Assignment, Content, LinkGroup, Machine, DEFAULT_LINK_KIND};
use crate::state::{AppState, SharedState};

fn now_string() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn is_wall_closed_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("vk error 214") || lower.contains("access to the wall is closed")
}

fn is_permanent_comment_error(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    lower.contains("comments are disabled")
        || lower.contains("no posts on the wall to comment")
        || lower.contains("comment was not published")
        || lower.contains("vk error 18:")
        || lower.contains("vk error 212:")
}

fn preview(content: &Content) -> String {
    let text = content.text.clone().unwrap_or_default();
    if text.trim().is_empty() {
        return content
            .filename
            .clone()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "без текста".to_string());
    }
    if text.chars().count() > 80 {
        format!("{}…", text.chars().take(80).collect::<String>())
    } else {
        text
    }
}

fn content_kind(content: &Content) -> String {
    let has_text = content
        .text
        .as_deref()
        .map(|text| !text.trim().is_empty())
        .unwrap_or(false);
    match (&content.storage_path, content.mime.as_deref()) {
        (Some(_), Some(mime)) if mime.starts_with("video/") => {
            if has_text { "text+video" } else { "video" }.to_string()
        }
        (Some(_), _) => if has_text { "text+image" } else { "image" }.to_string(),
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
        kind: assignment.link_kind.clone(),
        method: None,
        content: content_payload,
    }
}

async fn release_link(
    state: &AppState,
    assignment: &Assignment,
    link_status: &str,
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
    Ok(())
}

/// Content is shared between accounts: it is never reserved or consumed. Each
/// machine keeps its own recent content IDs on the account document, so the
/// rotation survives clearing assignment history. Prefer content this account
/// has not used recently, then fall back to the least recently used item.
async fn pick_content(
    state: &AppState,
    recent_ids: &[ObjectId],
) -> anyhow::Result<Option<Content>> {
    if !recent_ids.is_empty() {
        let fresh = state
            .contents
            .find_one(doc! {
                "status": "available",
                "_id": { "$nin": recent_ids.to_vec() },
            })
            .sort(doc! { "_id": 1 })
            .await?;
        if fresh.is_some() {
            return Ok(fresh);
        }

        for content_id in recent_ids {
            let content = state
                .contents
                .find_one(doc! {
                    "_id": content_id,
                    "status": "available",
                })
                .await?;
            if content.is_some() {
                return Ok(content);
            }
        }
    }

    Ok(state
        .contents
        .find_one(doc! { "status": "available" })
        .sort(doc! { "_id": 1 })
        .await?)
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

    release_link(state, assignment, "available").await?;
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
        tracing::debug!(
            machine = %machine.machine_name,
            in_flight,
            max = state.cfg.max_in_flight.max(1),
            "claim skipped: in-flight limit reached"
        );
        return Ok(None);
    }

    if state.cfg.daily_post_limit > 0 {
        let today = crate::tokens::day_key_gmt3();
        let completed_today = if machine.daily_day.as_deref() == Some(today.as_str()) {
            machine.daily_completed
        } else {
            0
        };
        if completed_today + in_flight as i64 >= state.cfg.daily_post_limit {
            tracing::debug!(
                machine = %machine.machine_name,
                completed_today,
                limit = state.cfg.daily_post_limit,
                "daily post limit reached"
            );
            return Ok(None);
        }
    }

    let assignment_id = ObjectId::new();
    let now = now_string();

    let groups: Vec<LinkGroup> = state.link_groups.find(doc! {}).await?.try_collect().await?;
    let active_groups: Vec<String> = groups
        .iter()
        .filter(|group| group.active)
        .map(|group| group.name.clone())
        .collect();
    let mut link_filter = doc! { "status": "available" };
    if !groups.is_empty() {
        link_filter.insert("group", doc! { "$in": active_groups.clone() });
    }
    let work_mode = state.work_mode.read().unwrap().clone();
    match work_mode.as_str() {
        "posts" => {
            link_filter.insert("kind", DEFAULT_LINK_KIND);
        }
        "comments" => {
            link_filter.insert("kind", "comment");
        }
        _ => {}
    }

    let link = state
        .links
        .find_one_and_update(
            link_filter,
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
        tracing::debug!(
            machine = %machine.machine_name,
            work_mode = %work_mode,
            active_groups = ?active_groups,
            "claim skipped: no available link for this work mode and active groups"
        );
        return Ok(None);
    };

    let Some(content) = pick_content(state, &machine.recent_content_ids).await? else {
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
        tracing::debug!(
            machine = %machine.machine_name,
            link = %link.url,
            "claim skipped: no available content (link released back to pool)"
        );
        return Ok(None);
    };

    let assignment = Assignment {
        id: assignment_id,
        machine_id: machine.machine_id,
        machine_name: machine.machine_name.clone(),
        link_id: link.id,
        link_url: link.url.clone(),
        link_kind: link.kind.clone(),
        content_id: content.id,
        content_kind: content_kind(&content),
        content_preview: preview(&content),
        status: "in_progress".to_string(),
        lease_expires_at: now_ms + state.cfg.lease_secs * 1000,
        result: None,
        post_url: None,
        error: None,
        created_at: now.clone(),
        finished_at: None,
    };

    if let Err(insert_error) = state.assignments.insert_one(&assignment).await {
        let _ = release_link(state, &assignment, "available").await;
        return Err(insert_error.into());
    }

    let recent_content_ids = doc! {
        "$slice": [
            {
                "$concatArrays": [
                    {
                        "$filter": {
                            "input": { "$ifNull": ["$recent_content_ids", []] },
                            "as": "content_id",
                            "cond": { "$ne": ["$$content_id", content.id] }
                        }
                    },
                    [content.id]
                ]
            },
            -50
        ]
    };
    let machine_update = vec![doc! {
        "$set": {
            "status": "online",
            "last_seen_at": now,
            "current_assignment_id": assignment_id,
            "recent_content_ids": recent_content_ids
        }
    }];
    state
        .machines
        .update_one(doc! { "_id": machine.machine_id }, machine_update)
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
    let post_url = result
        .as_ref()
        .and_then(|value| value.get("url"))
        .and_then(|value| value.as_str())
        .map(str::to_string);
    let mut set = doc! { "status": "completed", "finished_at": now.clone() };
    if let Some(url) = post_url {
        set.insert("post_url", url);
    }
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

    release_link(state, &assignment, "used").await?;
    state
        .links
        .update_one(
            doc! { "_id": assignment.link_id, "status": "used" },
            doc! { "$set": { "used_at": now_ms } },
        )
        .await?;
    let today = crate::tokens::day_key_gmt3();
    let update = vec![doc! {
        "$set": {
            "completed": { "$add": [ { "$ifNull": ["$completed", 0] }, 1 ] },
            "daily_completed": {
                "$cond": [
                    { "$eq": ["$daily_day", &today] },
                    { "$add": [ { "$ifNull": ["$daily_completed", 0] }, 1 ] },
                    1
                ]
            },
            "daily_day": &today,
            "status": "online",
            "last_seen_at": &now,
            "current_assignment_id": "$$REMOVE"
        }
    }];
    state
        .machines
        .update_one(doc! { "_id": machine_id }, update)
        .await?;

    if state.cfg.daily_post_limit > 0 {
        if let Some(machine) = state.machines.find_one(doc! { "_id": machine_id }).await? {
            if machine.daily_day.as_deref() == Some(today.as_str())
                && machine.daily_completed >= state.cfg.daily_post_limit
            {
                tracing::info!(
                    machine = %assignment.machine_name,
                    completed_today = machine.daily_completed,
                    limit = state.cfg.daily_post_limit,
                    "daily post limit reached"
                );
            }
        }
    }

    Ok(true)
}

pub async fn init_daily_counters(state: &AppState) -> anyhow::Result<()> {
    let today = crate::tokens::day_key_gmt3();
    let day_start = crate::tokens::day_start_gmt3();
    let machines: Vec<Machine> = state.machines.find(doc! {}).await?.try_collect().await?;
    for machine in machines {
        if machine.daily_day.as_deref() == Some(today.as_str()) {
            continue;
        }
        let count = state
            .assignments
            .count_documents(doc! {
                "machine_id": machine.id,
                "status": "completed",
                "finished_at": { "$gte": &day_start },
            })
            .await? as i64;
        state
            .machines
            .update_one(
                doc! { "_id": machine.id },
                doc! { "$set": { "daily_day": &today, "daily_completed": count } },
            )
            .await?;
    }
    Ok(())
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
            doc! { "$set": { "status": "failed", "error": &error, "finished_at": now.clone() } },
        )
        .await?;

    if updated.modified_count == 0 {
        return Ok(true);
    }

    if assignment.link_kind == "comment" && is_permanent_comment_error(&error) {
        release_link(state, &assignment, "dead").await?;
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
        state
            .assignments
            .delete_one(doc! { "_id": assignment_id, "machine_id": machine_id })
            .await?;
        tracing::info!(
            link = %assignment.link_url,
            error = %error,
            "comment was not published; link marked dead and assignment removed from history"
        );
        return Ok(true);
    }

    let wall_closed = is_wall_closed_error(&error);
    let failed_attempts = state
        .assignments
        .count_documents(doc! { "link_id": assignment.link_id, "status": "failed" })
        .await?;
    let link_status = if !wall_closed && retry && failed_attempts < 3 {
        "available"
    } else {
        "dead"
    };
    release_link(state, &assignment, link_status).await?;
    if wall_closed {
        state
            .links
            .delete_one(doc! { "_id": assignment.link_id })
            .await?;
        tracing::info!(
            link = %assignment.link_url,
            "deleted link: VK wall is closed (error 214)"
        );
    }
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

    release_link(state, &assignment, "available").await?;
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

    let links = state.links.update_many(filter, update).await?;
    if links.modified_count > 0 {
        tracing::info!(
            links = links.modified_count,
            "reset used links back to available"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_permanent_comment_errors() {
        assert!(is_permanent_comment_error(
            "comments are disabled on the latest post"
        ));
        assert!(is_permanent_comment_error(
            "no posts on the wall to comment"
        ));
        assert!(is_permanent_comment_error("VK error 212: access denied"));
        assert!(is_permanent_comment_error(
            "VK did not return a valid comment id; the comment was not published"
        ));
        assert!(!is_permanent_comment_error("VK request failed: timeout"));
    }

    #[test]
    fn classifies_wall_closed_errors() {
        assert!(is_wall_closed_error(
            "VK error 214: access to the wall is closed"
        ));
        assert!(!is_wall_closed_error("VK error 212: access denied"));
    }
}
