use std::collections::HashMap;

use axum::{
    body::Body,
    extract::{Multipart, Path, Query, Request, State},
    http::StatusCode,
    response::Response,
    Json,
};
use futures::TryStreamExt;
use mongodb::bson::{doc, oid::ObjectId};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use swarm_shared::{ImportUrlsRequest, LoginRequest, LoginResponse};

use crate::auth;
use crate::claim;
use crate::error::{bad, conflict, internal, not_found, ApiError};
use crate::json::to_json;
use crate::models::{Assignment, Content, Link, Machine, RevokedToken};
use crate::state::SharedState;

#[derive(Debug, Deserialize)]
pub struct CreateLink {
    url: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateMachine {
    #[serde(default)]
    name: Option<String>,
    access_token: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateMachineToken {
    access_token: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateLink {
    url: String,
}

#[derive(Debug, Deserialize)]
pub struct SetStatus {
    status: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSettings {
    reset_after_secs: i64,
}

fn parse_id(raw: &str) -> Result<ObjectId, ApiError> {
    ObjectId::parse_str(raw).map_err(|_| bad("invalid id"))
}

pub async fn login(
    State(state): State<SharedState>,
    Json(body): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    if body.username != state.cfg.admin_username || body.password != state.cfg.admin_password {
        return Err((StatusCode::UNAUTHORIZED, "invalid credentials".into()));
    }
    let token = auth::issue_token(&state.cfg, &body.username).map_err(internal)?;
    Ok(Json(LoginResponse {
        token,
        username: body.username,
    }))
}

pub async fn logout(
    State(state): State<SharedState>,
    req: Request,
) -> Result<StatusCode, ApiError> {
    let token = auth::token_from_request(&req)
        .ok_or((StatusCode::UNAUTHORIZED, "missing token".to_string()))?;
    let exp = auth::verify_token_exp(&state.cfg, &token)
        .ok_or((StatusCode::UNAUTHORIZED, "invalid token".to_string()))?;

    let revoked = RevokedToken {
        id: ObjectId::new(),
        token_hash: auth::hash_token(&token),
        expires_at: mongodb::bson::DateTime::from_millis(exp as i64 * 1000),
        revoked_at: chrono::Utc::now().to_rfc3339(),
    };

    if let Err(error) = state.revoked_tokens.insert_one(&revoked).await {
        if !error.to_string().contains("11000") {
            return Err(internal(error));
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn me(State(state): State<SharedState>) -> Json<Value> {
    Json(json!({ "username": state.cfg.admin_username }))
}

pub async fn list_links(
    State(state): State<SharedState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let filter = match query.get("status") {
        Some(status) if !status.is_empty() => doc! { "status": status },
        _ => doc! {},
    };
    let links: Vec<Link> = state
        .links
        .find(filter)
        .sort(doc! { "created_at": -1 })
        .limit(2000)
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;
    Ok(Json(to_json(&links)))
}

pub async fn create_link(
    State(state): State<SharedState>,
    Json(body): Json<CreateLink>,
) -> Result<Json<Value>, ApiError> {
    let url = body.url.trim().to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(bad("url must start with http:// or https://"));
    }

    let link = Link {
        id: ObjectId::new(),
        url,
        status: "available".to_string(),
        reserved_by: None,
        reserved_at: None,
        assignment_id: None,
        used_at: None,
        created_at: chrono::Utc::now().to_rfc3339(),
    };

    if let Err(error) = state.links.insert_one(&link).await {
        if error.to_string().contains("11000") {
            return Err(conflict("this link already exists"));
        }
        return Err(internal(error));
    }
    Ok(Json(to_json(&link)))
}

pub async fn import_links(
    State(state): State<SharedState>,
    Json(body): Json<ImportUrlsRequest>,
) -> Result<Json<Value>, ApiError> {
    let mut inserted = 0u64;
    let mut skipped = 0u64;
    for raw in body.urls {
        let url = raw.trim().to_string();
        if url.is_empty() || (!url.starts_with("http://") && !url.starts_with("https://")) {
            skipped += 1;
            continue;
        }
        let link = Link {
            id: ObjectId::new(),
            url,
            status: "available".to_string(),
            reserved_by: None,
            reserved_at: None,
            assignment_id: None,
            used_at: None,
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        match state.links.insert_one(&link).await {
            Ok(_) => inserted += 1,
            Err(error) if error.to_string().contains("11000") => skipped += 1,
            Err(error) => return Err(internal(error)),
        }
    }
    Ok(Json(json!({ "inserted": inserted, "skipped": skipped })))
}

pub async fn delete_link(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let Some(link) = state
        .links
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("link not found"));
    };
    if link.status == "reserved" {
        return Err(conflict("link is currently assigned to a machine"));
    }
    state
        .links
        .delete_one(doc! { "_id": id })
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn update_link(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateLink>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_id(&id)?;
    let url = body.url.trim().to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(bad("url must start with http:// or https://"));
    }

    let Some(link) = state
        .links
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("link not found"));
    };
    if link.status == "reserved" {
        return Err(conflict("link is currently assigned to a machine"));
    }

    if let Err(error) = state
        .links
        .update_one(doc! { "_id": id }, doc! { "$set": { "url": url } })
        .await
    {
        if error.to_string().contains("11000") {
            return Err(conflict("this link already exists"));
        }
        return Err(internal(error));
    }

    let link = state
        .links
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("link not found"))?;
    Ok(Json(to_json(&link)))
}

pub async fn list_contents(State(state): State<SharedState>) -> Result<Json<Value>, ApiError> {
    let contents: Vec<Content> = state
        .contents
        .find(doc! {})
        .sort(doc! { "created_at": -1 })
        .limit(2000)
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;
    Ok(Json(to_json(&contents)))
}

fn extension_from(filename: Option<&str>, mime: Option<&str>) -> &'static str {
    if let Some(filename) = filename {
        if let Some(ext) = filename.rsplit_once('.').map(|(_, ext)| ext) {
            let ext = ext.to_ascii_lowercase();
            if matches!(
                ext.as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg"
            ) {
                return match ext.as_str() {
                    "png" => "png",
                    "gif" => "gif",
                    "webp" => "webp",
                    "bmp" => "bmp",
                    "svg" => "svg",
                    _ => "jpg",
                };
            }
        }
    }
    match mime.unwrap_or("") {
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        _ => "jpg",
    }
}

pub async fn create_content(
    State(state): State<SharedState>,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let mut text: Option<String> = None;
    let mut filename: Option<String> = None;
    let mut file_mime: Option<String> = None;
    let mut bytes: Option<Vec<u8>> = None;

    while let Some(field) = multipart.next_field().await.map_err(internal)? {
        let field_name = field.name().unwrap_or("").to_string();
        let file_name = field.file_name().map(|v| v.to_string());
        let content_type = field.content_type().map(|v| v.to_string());
        let data = field.bytes().await.map_err(internal)?;

        match field_name.as_str() {
            "text" => text = Some(String::from_utf8_lossy(&data).to_string()),
            "image" | "file" => {
                filename = file_name;
                file_mime = content_type;
                bytes = Some(data.to_vec());
            }
            _ => {}
        }
    }

    let text = text.unwrap_or_default().trim().to_string();
    if text.is_empty() {
        return Err(bad("text is required"));
    }

    let id = ObjectId::new();
    let created_at = chrono::Utc::now().to_rfc3339();
    let mut storage_path = None;
    let mut stored_mime = None;

    if let Some(data) = bytes {
        if data.is_empty() {
            return Err(bad("image file is empty"));
        }
        let mime_value = file_mime.unwrap_or_else(|| "application/octet-stream".to_string());
        let ext = extension_from(filename.as_deref(), Some(&mime_value));
        let disk_name = format!("{}.{}", id.to_hex(), ext);
        tokio::fs::create_dir_all(&state.cfg.upload_dir)
            .await
            .map_err(internal)?;
        tokio::fs::write(
            std::path::Path::new(&state.cfg.upload_dir).join(&disk_name),
            &data,
        )
        .await
        .map_err(internal)?;
        storage_path = Some(disk_name);
        stored_mime = Some(mime_value);
    }

    let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
    let content = Content {
        id,
        kind: "text".to_string(),
        text: Some(text),
        filename,
        mime: stored_mime,
        storage_path,
        hash: Some(hash),
        status: "available".to_string(),
        reserved_by: None,
        reserved_at: None,
        assignment_id: None,
        used_at: None,
        created_at,
    };

    if let Err(error) = state.contents.insert_one(&content).await {
        if let Some(path) = &content.storage_path {
            let _ = tokio::fs::remove_file(std::path::Path::new(&state.cfg.upload_dir).join(path))
                .await;
        }
        if error.to_string().contains("11000") {
            return Err(conflict("this text content already exists"));
        }
        return Err(internal(error));
    }
    Ok(Json(to_json(&content)))
}

pub async fn update_content(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let id = parse_id(&id)?;
    let Some(content) = state
        .contents
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("content not found"));
    };
    if content.status == "reserved" {
        return Err(conflict("content is currently assigned to a machine"));
    }

    let mut text: Option<String> = None;
    let mut filename: Option<String> = None;
    let mut file_mime: Option<String> = None;
    let mut bytes: Option<Vec<u8>> = None;

    while let Some(field) = multipart.next_field().await.map_err(internal)? {
        let field_name = field.name().unwrap_or("").to_string();
        let file_name = field.file_name().map(|v| v.to_string());
        let content_type = field.content_type().map(|v| v.to_string());
        let data = field.bytes().await.map_err(internal)?;

        match field_name.as_str() {
            "text" => text = Some(String::from_utf8_lossy(&data).to_string()),
            "image" | "file" => {
                filename = file_name;
                file_mime = content_type;
                bytes = Some(data.to_vec());
            }
            _ => {}
        }
    }

    let text = text.unwrap_or_default().trim().to_string();
    if text.is_empty() {
        return Err(bad("text is required"));
    }

    let mut set = doc! {
        "text": &text,
        "hash": format!("{:x}", Sha256::digest(text.as_bytes())),
    };

    let mut new_file: Option<String> = None;
    if let Some(data) = bytes {
        if data.is_empty() {
            return Err(bad("image file is empty"));
        }
        let mime_value = file_mime.unwrap_or_else(|| "application/octet-stream".to_string());
        let ext = extension_from(filename.as_deref(), Some(&mime_value));
        let disk_name = format!("{}.{}", id.to_hex(), ext);
        tokio::fs::create_dir_all(&state.cfg.upload_dir)
            .await
            .map_err(internal)?;
        tokio::fs::write(
            std::path::Path::new(&state.cfg.upload_dir).join(&disk_name),
            &data,
        )
        .await
        .map_err(internal)?;
        set.insert("storage_path", &disk_name);
        set.insert("mime", &mime_value);
        set.insert("filename", filename.clone().unwrap_or_default());
        new_file = Some(disk_name);
    }

    if let Err(error) = state
        .contents
        .update_one(doc! { "_id": id }, doc! { "$set": set })
        .await
    {
        if let Some(path) = &new_file {
            let _ = tokio::fs::remove_file(std::path::Path::new(&state.cfg.upload_dir).join(path))
                .await;
        }
        if error.to_string().contains("11000") {
            return Err(conflict("this text content already exists"));
        }
        return Err(internal(error));
    }

    if let Some(path) = new_file {
        if let Some(old_path) = content.storage_path {
            if old_path != path {
                let _ = tokio::fs::remove_file(
                    std::path::Path::new(&state.cfg.upload_dir).join(old_path),
                )
                .await;
            }
        }
    }

    let content = state
        .contents
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("content not found"))?;
    Ok(Json(to_json(&content)))
}

pub(crate) async fn serve_media(state: &SharedState, id: ObjectId) -> Result<Response, ApiError> {
    let Some(content) = state
        .contents
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("content not found"));
    };
    let Some(storage_path) = content.storage_path else {
        return Err(not_found("content has no media"));
    };
    let bytes = tokio::fs::read(std::path::Path::new(&state.cfg.upload_dir).join(storage_path))
        .await
        .map_err(internal)?;
    let mime = content
        .mime
        .unwrap_or_else(|| "application/octet-stream".into());
    Response::builder()
        .header("content-type", mime)
        .header("cache-control", "private, max-age=3600")
        .body(Body::from(bytes))
        .map_err(internal)
}

pub async fn get_content_media(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    serve_media(&state, parse_id(&id)?).await
}

pub async fn delete_content(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let Some(content) = state
        .contents
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("content not found"));
    };
    if content.status == "reserved" {
        return Err(conflict("content is currently assigned to a machine"));
    }
    if let Some(storage_path) = content.storage_path {
        let _ =
            tokio::fs::remove_file(std::path::Path::new(&state.cfg.upload_dir).join(storage_path))
                .await;
    }
    state
        .contents
        .delete_one(doc! { "_id": id })
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

fn validate_manual_status(status: &str) -> Result<(), ApiError> {
    match status {
        "available" | "used" | "dead" => Ok(()),
        _ => Err(bad("status must be available, used or dead")),
    }
}

async fn cancel_assignment(
    state: &SharedState,
    assignment_id: Option<ObjectId>,
) -> Result<(), ApiError> {
    if let Some(assignment_id) = assignment_id {
        state
            .assignments
            .update_one(
                doc! { "_id": assignment_id, "status": "in_progress" },
                doc! { "$set": {
                    "status": "cancelled",
                    "finished_at": chrono::Utc::now().to_rfc3339()
                } },
            )
            .await
            .map_err(internal)?;
    }
    Ok(())
}

pub async fn set_link_status(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(body): Json<SetStatus>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_id(&id)?;
    validate_manual_status(&body.status)?;
    let Some(link) = state
        .links
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("link not found"));
    };

    cancel_assignment(&state, link.assignment_id).await?;

    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut set = doc! { "status": &body.status };
    let mut unset = doc! { "reserved_by": "", "reserved_at": "", "assignment_id": "" };
    if body.status == "used" {
        set.insert("used_at", now_ms);
    } else {
        unset.insert("used_at", "");
    }

    state
        .links
        .update_one(doc! { "_id": id }, doc! { "$set": set, "$unset": unset })
        .await
        .map_err(internal)?;

    let link = state
        .links
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("link not found"))?;
    Ok(Json(to_json(&link)))
}

pub async fn set_content_status(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(body): Json<SetStatus>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_id(&id)?;
    validate_manual_status(&body.status)?;
    let Some(content) = state
        .contents
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("content not found"));
    };

    cancel_assignment(&state, content.assignment_id).await?;

    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut set = doc! { "status": &body.status };
    let mut unset = doc! { "reserved_by": "", "reserved_at": "", "assignment_id": "" };
    if body.status == "used" {
        set.insert("used_at", now_ms);
    } else {
        unset.insert("used_at", "");
    }

    state
        .contents
        .update_one(doc! { "_id": id }, doc! { "$set": set, "$unset": unset })
        .await
        .map_err(internal)?;

    let content = state
        .contents
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("content not found"))?;
    Ok(Json(to_json(&content)))
}

pub async fn get_settings(State(state): State<SharedState>) -> Json<Value> {
    Json(json!({
        "reset_after_secs": crate::settings::current_reset_secs(&state)
    }))
}

pub async fn update_settings(
    State(state): State<SharedState>,
    Json(body): Json<UpdateSettings>,
) -> Result<Json<Value>, ApiError> {
    if body.reset_after_secs < 0 {
        return Err(bad("reset interval cannot be negative"));
    }
    crate::settings::update_reset_secs(&state, body.reset_after_secs)
        .await
        .map_err(internal)?;
    Ok(Json(json!({ "reset_after_secs": body.reset_after_secs })))
}

fn machine_view(machine: &Machine) -> Value {
    let mut value = to_json(machine);
    if let Some(object) = value.as_object_mut() {
        object.remove("token_hash");
    }
    value
}

pub async fn list_machines(State(state): State<SharedState>) -> Result<Json<Vec<Value>>, ApiError> {
    let machines: Vec<Machine> = state
        .machines
        .find(doc! {})
        .sort(doc! { "created_at": -1 })
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;
    Ok(Json(machines.iter().map(machine_view).collect()))
}

pub async fn create_machine(
    State(state): State<SharedState>,
    Json(body): Json<CreateMachine>,
) -> Result<Json<Value>, ApiError> {
    let access_token = body.access_token.trim().to_string();
    if access_token.is_empty() {
        return Err(bad("access token is required"));
    }

    let profile = crate::vk::whoami(&state.cfg, &access_token)
        .await
        .map_err(bad)?;
    let name = body
        .name
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| profile.display_name());

    let machine = Machine {
        id: ObjectId::new(),
        name,
        token_hash: auth::hash_token(&access_token),
        status: "offline".to_string(),
        vk_user_id: Some(profile.id),
        screen_name: profile.screen_name.clone(),
        last_seen_at: None,
        current_assignment_id: None,
        completed: 0,
        failed: 0,
        created_at: chrono::Utc::now().to_rfc3339(),
    };

    if let Err(error) = state.machines.insert_one(&machine).await {
        if error.to_string().contains("11000") {
            return Err(conflict("this access token is already registered"));
        }
        return Err(internal(error));
    }
    Ok(Json(json!({ "machine": machine_view(&machine) })))
}

pub async fn rotate_machine_token(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateMachineToken>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_id(&id)?;
    if state
        .machines
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
        .is_none()
    {
        return Err(not_found("machine not found"));
    }

    let access_token = body.access_token.trim().to_string();
    if access_token.is_empty() {
        return Err(bad("access token is required"));
    }
    let profile = crate::vk::whoami(&state.cfg, &access_token)
        .await
        .map_err(bad)?;

    if let Err(error) = state
        .machines
        .update_one(
            doc! { "_id": id },
            doc! { "$set": {
                "token_hash": auth::hash_token(&access_token),
                "vk_user_id": profile.id,
                "screen_name": profile.screen_name.clone(),
            } },
        )
        .await
    {
        if error.to_string().contains("11000") {
            return Err(conflict("this access token is already registered"));
        }
        return Err(internal(error));
    }

    let machine = state
        .machines
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("machine not found"))?;
    Ok(Json(json!({ "machine": machine_view(&machine) })))
}

pub async fn toggle_machine(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let id = parse_id(&id)?;
    let Some(mut machine) = state
        .machines
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("machine not found"));
    };
    machine.status = if machine.status == "disabled" {
        "offline".to_string()
    } else {
        "disabled".to_string()
    };
    state
        .machines
        .update_one(
            doc! { "_id": id },
            doc! { "$set": { "status": &machine.status } },
        )
        .await
        .map_err(internal)?;
    Ok(Json(machine_view(&machine)))
}

pub async fn delete_machine(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    if let Some(assignment) = state
        .assignments
        .find_one(doc! { "machine_id": id, "status": "in_progress" })
        .await
        .map_err(internal)?
    {
        claim::release(&state, id, assignment.id)
            .await
            .map_err(internal)?;
    }
    state
        .machines
        .delete_one(doc! { "_id": id })
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_assignments(
    State(state): State<SharedState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let filter = match query.get("status") {
        Some(status) if !status.is_empty() => doc! { "status": status },
        _ => doc! {},
    };
    let assignments: Vec<Assignment> = state
        .assignments
        .find(filter)
        .sort(doc! { "created_at": -1 })
        .limit(500)
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;
    Ok(Json(to_json(&assignments)))
}

pub async fn release_assignment(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let Some(assignment) = state
        .assignments
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("assignment not found"));
    };
    claim::release(&state, assignment.machine_id, id)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn stats(State(state): State<SharedState>) -> Result<Json<Value>, ApiError> {
    let links_available = state
        .links
        .count_documents(doc! { "status": "available" })
        .await
        .map_err(internal)?;
    let links_reserved = state
        .links
        .count_documents(doc! { "status": "reserved" })
        .await
        .map_err(internal)?;
    let links_used = state
        .links
        .count_documents(doc! { "status": "used" })
        .await
        .map_err(internal)?;
    let links_dead = state
        .links
        .count_documents(doc! { "status": "dead" })
        .await
        .map_err(internal)?;

    let contents_available = state
        .contents
        .count_documents(doc! { "status": "available" })
        .await
        .map_err(internal)?;
    let contents_reserved = state
        .contents
        .count_documents(doc! { "status": "reserved" })
        .await
        .map_err(internal)?;
    let contents_used = state
        .contents
        .count_documents(doc! { "status": "used" })
        .await
        .map_err(internal)?;

    let machines_online = state
        .machines
        .count_documents(doc! { "status": "online" })
        .await
        .map_err(internal)?;
    let machines_offline = state
        .machines
        .count_documents(doc! { "status": "offline" })
        .await
        .map_err(internal)?;
    let machines_disabled = state
        .machines
        .count_documents(doc! { "status": "disabled" })
        .await
        .map_err(internal)?;

    let assignments_in_progress = state
        .assignments
        .count_documents(doc! { "status": "in_progress" })
        .await
        .map_err(internal)?;
    let assignments_completed = state
        .assignments
        .count_documents(doc! { "status": "completed" })
        .await
        .map_err(internal)?;
    let assignments_failed = state
        .assignments
        .count_documents(doc! { "status": "failed" })
        .await
        .map_err(internal)?;
    let assignments_expired = state
        .assignments
        .count_documents(doc! { "status": "expired" })
        .await
        .map_err(internal)?;

    Ok(Json(json!({
        "links": {
            "available": links_available,
            "reserved": links_reserved,
            "used": links_used,
            "dead": links_dead,
        },
        "contents": {
            "available": contents_available,
            "reserved": contents_reserved,
            "used": contents_used,
        },
        "machines": {
            "online": machines_online,
            "offline": machines_offline,
            "disabled": machines_disabled,
        },
        "assignments": {
            "in_progress": assignments_in_progress,
            "completed": assignments_completed,
            "failed": assignments_failed,
            "expired": assignments_expired,
        }
    })))
}
