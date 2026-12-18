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
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::io::ReaderStream;

use crate::auth;
use crate::claim;
use crate::error::{bad, conflict, internal, not_found, ApiError};
use crate::json::to_json;
use crate::models::{
    Assignment, Content, JoinRequest, Link, LinkGroup, Machine, RevokedToken, DEFAULT_LINK_GROUP,
    DEFAULT_LINK_KIND,
};
use crate::state::SharedState;

#[derive(Debug, Deserialize)]
pub struct CreateLink {
    url: String,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateLinkGroup {
    name: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateLinkGroup {
    name: String,
    active: bool,
}

#[derive(Debug, Deserialize)]
pub struct DeleteLinkGroup {
    name: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateMachine {
    #[serde(default)]
    name: Option<String>,
    access_token: String,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    vk_user_id: Option<i64>,
    #[serde(default)]
    screen_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateMachineToken {
    access_token: String,
    #[serde(default)]
    expires_in: Option<i64>,
    #[serde(default)]
    vk_user_id: Option<i64>,
    #[serde(default)]
    screen_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateLink {
    url: String,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SetWorkerMode {
    mode: String,
}

#[derive(Debug, Deserialize)]
pub struct SetStatus {
    status: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateSettings {
    reset_after_secs: i64,
}

#[derive(Debug, Deserialize)]
pub struct CompleteJoinRequest {
    ok: bool,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    joined: Option<bool>,
}

fn parse_id(raw: &str) -> Result<ObjectId, ApiError> {
    ObjectId::parse_str(raw).map_err(|_| bad("некорректный id"))
}

fn link_key(url: &str) -> &str {
    let url = url.split(['?', '#']).next().unwrap_or(url);
    let path = match url.split_once("://").map(|(_, rest)| rest) {
        Some(rest) => match rest.find('/') {
            Some(index) => &rest[index..],
            None => return "",
        },
        None => url,
    };
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

fn escape_regex(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(
            ch,
            '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
        ) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

async fn link_key_exists(
    state: &SharedState,
    key: &str,
    kind: &str,
    exclude: Option<ObjectId>,
) -> Result<bool, ApiError> {
    if key.is_empty() {
        return Ok(false);
    }
    let pattern = format!(r"(^|/){}/?([?#].*)?$", escape_regex(key));
    let mut filter = doc! { "url": { "$regex": pattern }, "kind": kind };
    if let Some(id) = exclude {
        filter.insert("_id", doc! { "$ne": id });
    }
    Ok(state
        .links
        .find_one(filter)
        .await
        .map_err(internal)?
        .is_some())
}

fn normalize_group(raw: Option<&str>) -> String {
    let name = raw.unwrap_or("").trim();
    if name.is_empty() {
        DEFAULT_LINK_GROUP.to_string()
    } else {
        name.chars().take(120).collect()
    }
}

fn normalize_kind(raw: Option<&str>) -> Result<String, ApiError> {
    match raw.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "" | "post" | "posts" => Ok(DEFAULT_LINK_KIND.to_string()),
        "comment" | "comments" => Ok("comment".to_string()),
        _ => Err(bad("пул ссылки должен быть post или comment")),
    }
}

async fn ensure_link_group(state: &SharedState, name: &str) -> Result<(), ApiError> {
    state
        .link_groups
        .update_one(
            doc! { "_id": name },
            doc! {
                "$setOnInsert": {
                    "active": true,
                    "created_at": chrono::Utc::now().to_rfc3339()
                }
            },
        )
        .upsert(true)
        .await
        .map_err(internal)?;
    Ok(())
}

fn token_expiry(state: &SharedState, expires_in: Option<i64>) -> Option<mongodb::bson::DateTime> {
    crate::tokens::expiry_from_secs(expires_in.unwrap_or(state.cfg.default_token_ttl_secs))
}

async fn ensure_content_idle(
    state: &SharedState,
    id: ObjectId,
    status: &str,
) -> Result<(), ApiError> {
    if status == "reserved" {
        return Err(conflict("контент сейчас выдан аккаунту"));
    }
    let in_progress = state
        .assignments
        .find_one(doc! { "content_id": id, "status": "in_progress" })
        .await
        .map_err(internal)?
        .is_some();
    if in_progress {
        return Err(conflict("контент сейчас используется аккаунтом"));
    }
    Ok(())
}

pub async fn login(
    State(state): State<SharedState>,
    Json(body): Json<LoginRequest>,
) -> Result<Json<LoginResponse>, ApiError> {
    if body.username != state.cfg.admin_username || body.password != state.cfg.admin_password {
        return Err((StatusCode::UNAUTHORIZED, "неверный логин или пароль".into()));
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
        .ok_or((StatusCode::UNAUTHORIZED, "отсутствует токен".to_string()))?;
    let exp = auth::verify_token_exp(&state.cfg, &token)
        .ok_or((StatusCode::UNAUTHORIZED, "некорректный токен".to_string()))?;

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
    let mut filter = match query.get("status") {
        Some(status) if !status.is_empty() => doc! { "status": status },
        _ => doc! {},
    };
    if let Some(group) = query.get("group").filter(|value| !value.is_empty()) {
        filter.insert("group", group);
    }
    if let Some(kind) = query.get("kind").filter(|value| !value.is_empty()) {
        filter.insert("kind", kind);
    }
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
        return Err(bad("URL должен начинаться с http:// или https://"));
    }
    let kind = normalize_kind(body.kind.as_deref())?;
    if link_key_exists(&state, link_key(&url), &kind, None).await? {
        return Err(conflict("такая ссылка уже существует в этом пуле"));
    }

    let group = normalize_group(body.group.as_deref());
    ensure_link_group(&state, &group).await?;

    let link = Link {
        id: ObjectId::new(),
        url,
        group,
        kind,
        status: "available".to_string(),
        reserved_by: None,
        reserved_at: None,
        assignment_id: None,
        used_at: None,
        created_at: chrono::Utc::now().to_rfc3339(),
    };

    if let Err(error) = state.links.insert_one(&link).await {
        if error.to_string().contains("11000") {
            return Err(conflict("такая ссылка уже существует"));
        }
        return Err(internal(error));
    }
    Ok(Json(to_json(&link)))
}

pub async fn import_links(
    State(state): State<SharedState>,
    Json(body): Json<ImportUrlsRequest>,
) -> Result<Json<Value>, ApiError> {
    let group = normalize_group(body.group.as_deref());
    ensure_link_group(&state, &group).await?;
    let kind = normalize_kind(body.kind.as_deref())?;

    let mut inserted = 0u64;
    let mut skipped = 0u64;
    for raw in body.urls {
        let url = raw.trim().to_string();
        if url.is_empty() || (!url.starts_with("http://") && !url.starts_with("https://")) {
            skipped += 1;
            continue;
        }
        if link_key_exists(&state, link_key(&url), &kind, None).await? {
            skipped += 1;
            continue;
        }
        let link = Link {
            id: ObjectId::new(),
            url,
            group: group.clone(),
            kind: kind.clone(),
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
        return Err(not_found("ссылка не найдена"));
    };
    if link.status == "reserved" {
        return Err(conflict("ссылка сейчас выдана аккаунту"));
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
        return Err(bad("URL должен начинаться с http:// или https://"));
    }

    let Some(link) = state
        .links
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("ссылка не найдена"));
    };
    if link.status == "reserved" {
        return Err(conflict("ссылка сейчас выдана аккаунту"));
    }
    let kind = match body.kind.as_deref() {
        Some(raw) => normalize_kind(Some(raw))?,
        None => link.kind.clone(),
    };
    if link_key_exists(&state, link_key(&url), &kind, Some(id)).await? {
        return Err(conflict("такая ссылка уже существует в этом пуле"));
    }

    let mut set = doc! { "url": url, "kind": kind };
    if let Some(raw_group) = body.group.as_deref() {
        let group = normalize_group(Some(raw_group));
        ensure_link_group(&state, &group).await?;
        set.insert("group", group);
    }

    if let Err(error) = state
        .links
        .update_one(doc! { "_id": id }, doc! { "$set": set })
        .await
    {
        if error.to_string().contains("11000") {
            return Err(conflict("такая ссылка уже существует"));
        }
        return Err(internal(error));
    }

    let link = state
        .links
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("ссылка не найдена"))?;
    Ok(Json(to_json(&link)))
}

fn bson_i64(value: Option<&mongodb::bson::Bson>) -> i64 {
    value
        .and_then(|value| value.as_i64().or_else(|| value.as_i32().map(i64::from)))
        .unwrap_or(0)
}

#[derive(Default)]
struct GroupCounts {
    total: i64,
    available: i64,
    reserved: i64,
    used: i64,
    dead: i64,
    post_total: i64,
    post_available: i64,
    comment_total: i64,
    comment_available: i64,
}

pub async fn list_link_groups(State(state): State<SharedState>) -> Result<Json<Value>, ApiError> {
    let pipeline = vec![doc! {
        "$group": {
            "_id": "$group",
            "total": { "$sum": 1 },
            "available": { "$sum": { "$cond": [{ "$eq": ["$status", "available"] }, 1, 0] } },
            "reserved": { "$sum": { "$cond": [{ "$eq": ["$status", "reserved"] }, 1, 0] } },
            "used": { "$sum": { "$cond": [{ "$eq": ["$status", "used"] }, 1, 0] } },
            "dead": { "$sum": { "$cond": [{ "$eq": ["$status", "dead"] }, 1, 0] } },
            "post_total": { "$sum": { "$cond": [{ "$eq": ["$kind", "post"] }, 1, 0] } },
            "post_available": { "$sum": { "$cond": [{ "$and": [
                { "$eq": ["$kind", "post"] },
                { "$eq": ["$status", "available"] }
            ] }, 1, 0] } },
            "comment_total": { "$sum": { "$cond": [{ "$eq": ["$kind", "comment"] }, 1, 0] } },
            "comment_available": { "$sum": { "$cond": [{ "$and": [
                { "$eq": ["$kind", "comment"] },
                { "$eq": ["$status", "available"] }
            ] }, 1, 0] } }
        }
    }];
    let count_docs: Vec<mongodb::bson::Document> = state
        .links
        .aggregate(pipeline)
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;
    let mut counts: HashMap<String, GroupCounts> = HashMap::new();
    for doc in count_docs {
        let name = doc.get_str("_id").unwrap_or(DEFAULT_LINK_GROUP).to_string();
        counts.insert(
            name,
            GroupCounts {
                total: bson_i64(doc.get("total")),
                available: bson_i64(doc.get("available")),
                reserved: bson_i64(doc.get("reserved")),
                used: bson_i64(doc.get("used")),
                dead: bson_i64(doc.get("dead")),
                post_total: bson_i64(doc.get("post_total")),
                post_available: bson_i64(doc.get("post_available")),
                comment_total: bson_i64(doc.get("comment_total")),
                comment_available: bson_i64(doc.get("comment_available")),
            },
        );
    }

    let groups: Vec<LinkGroup> = state
        .link_groups
        .find(doc! {})
        .sort(doc! { "_id": 1 })
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;

    let mut known = std::collections::HashSet::new();
    let mut result = Vec::new();
    for group in groups {
        known.insert(group.name.clone());
        let counts = counts.remove(&group.name).unwrap_or_default();
        result.push(json!({
            "name": group.name,
            "active": group.active,
            "total": counts.total,
            "available": counts.available,
            "reserved": counts.reserved,
            "used": counts.used,
            "dead": counts.dead,
            "post_total": counts.post_total,
            "post_available": counts.post_available,
            "comment_total": counts.comment_total,
            "comment_available": counts.comment_available,
            "created_at": group.created_at
        }));
    }
    for (name, counts) in counts {
        if known.contains(&name) {
            continue;
        }
        // Repair groups created before the collection existed.
        ensure_link_group(&state, &name).await?;
        result.push(json!({
            "name": name,
            "active": true,
            "total": counts.total,
            "available": counts.available,
            "reserved": counts.reserved,
            "used": counts.used,
            "dead": counts.dead,
            "post_total": counts.post_total,
            "post_available": counts.post_available,
            "comment_total": counts.comment_total,
            "comment_available": counts.comment_available,
            "created_at": Value::Null
        }));
    }
    result.sort_by(|a, b| {
        a.get("name")
            .and_then(Value::as_str)
            .cmp(&b.get("name").and_then(Value::as_str))
    });
    Ok(Json(Value::Array(result)))
}

pub async fn create_link_group(
    State(state): State<SharedState>,
    Json(body): Json<CreateLinkGroup>,
) -> Result<Json<Value>, ApiError> {
    if body.name.trim().is_empty() {
        return Err(bad("название группы не может быть пустым"));
    }
    let name = normalize_group(Some(&body.name));
    ensure_link_group(&state, &name).await?;
    let group = state
        .link_groups
        .find_one(doc! { "_id": &name })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("группа не найдена"))?;
    Ok(Json(json!({
        "name": group.name,
        "active": group.active,
        "created_at": group.created_at
    })))
}

pub async fn update_link_group(
    State(state): State<SharedState>,
    Json(body): Json<UpdateLinkGroup>,
) -> Result<Json<Value>, ApiError> {
    if body.name.trim().is_empty() {
        return Err(bad("название группы не может быть пустым"));
    }
    let name = normalize_group(Some(&body.name));
    let updated = state
        .link_groups
        .update_one(
            doc! { "_id": &name },
            doc! { "$set": { "active": body.active } },
        )
        .await
        .map_err(internal)?;
    if updated.matched_count == 0 {
        return Err(not_found("группа не найдена"));
    }
    let group = state
        .link_groups
        .find_one(doc! { "_id": &name })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("группа не найдена"))?;
    Ok(Json(json!({
        "name": group.name,
        "active": group.active,
        "created_at": group.created_at
    })))
}

pub async fn delete_link_group(
    State(state): State<SharedState>,
    Json(body): Json<DeleteLinkGroup>,
) -> Result<Json<Value>, ApiError> {
    if body.name.trim().is_empty() {
        return Err(bad("название группы не может быть пустым"));
    }
    let name = normalize_group(Some(&body.name));
    let group = state
        .link_groups
        .find_one(doc! { "_id": &name })
        .await
        .map_err(internal)?;
    let links: Vec<Link> = state
        .links
        .find(doc! { "group": &name })
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;
    if group.is_none() && links.is_empty() {
        return Err(not_found("группа не найдена"));
    }

    for link in &links {
        if link.status != "reserved" {
            continue;
        }
        if let Some(assignment_id) = link.assignment_id {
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
            state
                .machines
                .update_one(
                    doc! { "current_assignment_id": assignment_id },
                    doc! { "$unset": { "current_assignment_id": "" } },
                )
                .await
                .map_err(internal)?;
        }
    }

    let deleted = state
        .links
        .delete_many(doc! { "group": &name })
        .await
        .map_err(internal)?;
    state
        .link_groups
        .delete_one(doc! { "_id": &name })
        .await
        .map_err(internal)?;

    Ok(Json(json!({
        "name": name,
        "deleted_links": deleted.deleted_count
    })))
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

fn canonical_ext(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "png",
        "jpg" | "jpeg" => "jpg",
        "gif" => "gif",
        "webp" => "webp",
        "bmp" => "bmp",
        "svg" => "svg",
        "mp4" => "mp4",
        "m4v" => "m4v",
        "mov" => "mov",
        "webm" => "webm",
        "mkv" => "mkv",
        "avi" => "avi",
        "3gp" => "3gp",
        "3g2" => "3g2",
        "mpg" | "mpeg" => "mpg",
        "ts" => "ts",
        "flv" => "flv",
        "wmv" => "wmv",
        _ => return None,
    })
}

fn mime_for_ext(ext: &str) -> &'static str {
    match ext {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "m4v" => "video/x-m4v",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "3gp" => "video/3gpp",
        "3g2" => "video/3gpp2",
        "mpg" => "video/mpeg",
        "ts" => "video/mp2t",
        "flv" => "video/x-flv",
        "wmv" => "video/x-ms-wmv",
        _ => "application/octet-stream",
    }
}

fn ext_for_mime(mime: &str) -> Option<&'static str> {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    Some(match mime.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/svg+xml" => "svg",
        "video/mp4" => "mp4",
        "video/x-m4v" => "m4v",
        "video/quicktime" => "mov",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "video/x-msvideo" => "avi",
        "video/3gpp" => "3gp",
        "video/3gpp2" => "3g2",
        "video/mpeg" => "mpg",
        "video/mp2t" => "ts",
        "video/x-flv" => "flv",
        "video/x-ms-wmv" => "wmv",
        _ => return None,
    })
}

fn normalize_media(filename: Option<&str>, provided: Option<&str>) -> (&'static str, String) {
    let from_name = filename
        .and_then(|name| name.rsplit_once('.').map(|(_, ext)| ext))
        .and_then(|ext| canonical_ext(&ext.to_ascii_lowercase()));
    let provided = provided.map(str::trim).filter(|mime| !mime.is_empty());
    let mime = match provided {
        Some(mime) if mime != "application/octet-stream" => mime.to_string(),
        _ => from_name
            .map(|ext| mime_for_ext(ext).to_string())
            .unwrap_or_else(|| "application/octet-stream".to_string()),
    };
    let ext = from_name.or_else(|| ext_for_mime(&mime)).unwrap_or("bin");
    (ext, mime)
}

fn media_kind(has_text: bool, mime: Option<&str>) -> &'static str {
    match (mime, has_text) {
        (Some(mime), true) if mime.starts_with("video/") => "text+video",
        (Some(_), true) => "text+image",
        (Some(mime), false) if mime.starts_with("video/") => "video",
        (Some(_), false) => "image",
        (None, _) => "text",
    }
}

async fn hash_file(state: &SharedState, relative: &str) -> Result<String, ApiError> {
    let path = std::path::Path::new(&state.cfg.upload_dir).join(relative);
    let mut file = tokio::fs::File::open(&path).await.map_err(internal)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).await.map_err(internal)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

async fn save_upload_field(
    state: &SharedState,
    id: ObjectId,
    mut field: axum::extract::multipart::Field<'_>,
) -> Result<(String, String, Option<String>, String), ApiError> {
    let filename = field.file_name().map(|value| value.to_string());
    let provided = field.content_type().map(|value| value.to_string());
    let (ext, mime) = normalize_media(filename.as_deref(), provided.as_deref());
    let disk_name = format!("{}.{}", id.to_hex(), ext);
    tokio::fs::create_dir_all(&state.cfg.upload_dir)
        .await
        .map_err(internal)?;
    let path = std::path::Path::new(&state.cfg.upload_dir).join(&disk_name);
    let mut file = tokio::fs::File::create(&path).await.map_err(internal)?;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    while let Some(chunk) = field.chunk().await.map_err(internal)? {
        total += chunk.len() as u64;
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(internal)?;
    }
    file.flush().await.map_err(internal)?;
    drop(file);
    if total == 0 {
        let _ = tokio::fs::remove_file(&path).await;
        return Err(bad("файл пуст"));
    }
    Ok((
        disk_name,
        mime,
        filename,
        format!("{:x}", hasher.finalize()),
    ))
}

pub async fn create_content(
    State(state): State<SharedState>,
    mut multipart: Multipart,
) -> Result<Json<Value>, ApiError> {
    let id = ObjectId::new();
    let mut text: Option<String> = None;
    let mut stored: Option<(String, String, Option<String>, String)> = None;

    while let Some(field) = multipart.next_field().await.map_err(internal)? {
        let field_name = field.name().unwrap_or("").to_string();
        match field_name.as_str() {
            "text" => {
                let data = field.bytes().await.map_err(internal)?;
                text = Some(String::from_utf8_lossy(&data).to_string());
            }
            "image" | "file" | "video" => {
                let new = save_upload_field(&state, id, field).await?;
                if let Some((old, _, _, _)) = stored.replace(new.clone()) {
                    if old != new.0 {
                        let _ = tokio::fs::remove_file(
                            std::path::Path::new(&state.cfg.upload_dir).join(old),
                        )
                        .await;
                    }
                }
            }
            _ => {}
        }
    }

    let text = text.unwrap_or_default().trim().to_string();
    if text.is_empty() && stored.is_none() {
        return Err(bad("нужен текст или файл"));
    }
    let has_text = !text.is_empty();

    let (storage_path, mime, filename, media_hash) = match stored {
        Some((disk_name, mime, filename, media_hash)) => {
            (Some(disk_name), Some(mime), filename, Some(media_hash))
        }
        None => (None, None, None, None),
    };
    let kind = media_kind(has_text, mime.as_deref()).to_string();
    let hash = if has_text {
        format!("{:x}", Sha256::digest(text.as_bytes()))
    } else {
        media_hash.expect("media-only content has a file hash")
    };
    let content = Content {
        id,
        kind,
        text: if has_text { Some(text) } else { None },
        filename,
        mime,
        storage_path,
        hash: Some(hash),
        status: "available".to_string(),
        reserved_by: None,
        reserved_at: None,
        assignment_id: None,
        used_at: None,
        created_at: chrono::Utc::now().to_rfc3339(),
    };

    if let Err(error) = state.contents.insert_one(&content).await {
        if let Some(path) = &content.storage_path {
            let _ = tokio::fs::remove_file(std::path::Path::new(&state.cfg.upload_dir).join(path))
                .await;
        }
        if error.to_string().contains("11000") {
            return Err(conflict("такой контент уже существует"));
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
        return Err(not_found("контент не найден"));
    };
    ensure_content_idle(&state, id, &content.status).await?;

    let mut text: Option<String> = None;
    let mut stored: Option<(String, String, Option<String>, String)> = None;

    while let Some(field) = multipart.next_field().await.map_err(internal)? {
        let field_name = field.name().unwrap_or("").to_string();
        match field_name.as_str() {
            "text" => {
                let data = field.bytes().await.map_err(internal)?;
                text = Some(String::from_utf8_lossy(&data).to_string());
            }
            "image" | "file" | "video" => {
                let new = save_upload_field(&state, id, field).await?;
                if let Some((old, _, _, _)) = stored.replace(new.clone()) {
                    if old != new.0 {
                        let _ = tokio::fs::remove_file(
                            std::path::Path::new(&state.cfg.upload_dir).join(old),
                        )
                        .await;
                    }
                }
            }
            _ => {}
        }
    }

    let text = text.unwrap_or_default().trim().to_string();
    let has_text = !text.is_empty();
    if !has_text && stored.is_none() && content.storage_path.is_none() {
        return Err(bad("нужен текст или файл"));
    }

    let hash = if has_text {
        format!("{:x}", Sha256::digest(text.as_bytes()))
    } else if let Some((_, _, _, media_hash)) = &stored {
        media_hash.clone()
    } else if let Some(path) = &content.storage_path {
        hash_file(&state, path).await?
    } else {
        return Err(bad("нужен текст или файл"));
    };

    let mut set = doc! {
        "text": &text,
        "hash": hash,
    };

    let mut new_file: Option<String> = None;
    let effective_mime = stored
        .as_ref()
        .map(|(_, mime, _, _)| mime.as_str())
        .or(content.mime.as_deref());
    set.insert("kind", media_kind(has_text, effective_mime));
    if let Some((disk, mime, filename, _)) = &stored {
        set.insert("storage_path", disk.as_str());
        set.insert("mime", mime.as_str());
        set.insert("filename", filename.clone().unwrap_or_default());
        new_file = Some(disk.clone());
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
            return Err(conflict("такой контент уже существует"));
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
        .ok_or_else(|| not_found("контент не найден"))?;
    Ok(Json(to_json(&content)))
}

pub(crate) async fn serve_media(state: &SharedState, id: ObjectId) -> Result<Response, ApiError> {
    let Some(content) = state
        .contents
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
    else {
        return Err(not_found("контент не найден"));
    };
    let Some(storage_path) = content.storage_path else {
        return Err(not_found("у контента нет медиа"));
    };
    let path = std::path::Path::new(&state.cfg.upload_dir).join(storage_path);
    let file = tokio::fs::File::open(&path).await.map_err(internal)?;
    let length = file.metadata().await.map_err(internal)?.len();
    let mime = content
        .mime
        .unwrap_or_else(|| "application/octet-stream".into());
    Response::builder()
        .header("content-type", mime)
        .header("content-length", length.to_string())
        .header("cache-control", "private, max-age=3600")
        .body(Body::from_stream(ReaderStream::new(file)))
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
        return Err(not_found("контент не найден"));
    };
    ensure_content_idle(&state, id, &content.status).await?;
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
        _ => Err(bad("статус должен быть available, used или dead")),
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
        return Err(not_found("ссылка не найдена"));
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
        .ok_or_else(|| not_found("ссылка не найдена"))?;
    Ok(Json(to_json(&link)))
}

pub async fn set_all_link_status(
    State(state): State<SharedState>,
    Json(body): Json<SetStatus>,
) -> Result<Json<Value>, ApiError> {
    validate_manual_status(&body.status)?;

    state
        .assignments
        .update_many(
            doc! { "status": "in_progress" },
            doc! { "$set": {
                "status": "cancelled",
                "finished_at": chrono::Utc::now().to_rfc3339()
            } },
        )
        .await
        .map_err(internal)?;

    let now_ms = chrono::Utc::now().timestamp_millis();
    let mut set = doc! { "status": &body.status };
    let mut unset = doc! { "reserved_by": "", "reserved_at": "", "assignment_id": "" };
    if body.status == "used" {
        set.insert("used_at", now_ms);
    } else {
        unset.insert("used_at", "");
    }

    let result = state
        .links
        .update_many(doc! {}, doc! { "$set": set, "$unset": unset })
        .await
        .map_err(internal)?;

    Ok(Json(json!({ "updated": result.modified_count })))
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
        return Err(not_found("контент не найден"));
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
        .ok_or_else(|| not_found("контент не найден"))?;
    Ok(Json(to_json(&content)))
}

pub async fn get_settings(State(state): State<SharedState>) -> Json<Value> {
    Json(json!({
        "reset_after_secs": crate::settings::current_reset_secs(&state)
    }))
}

pub async fn get_worker(State(state): State<SharedState>) -> Json<Value> {
    Json(json!({
        "running": crate::settings::worker_running(&state),
        "mode": crate::settings::current_work_mode(&state)
    }))
}

pub async fn set_worker_mode(
    State(state): State<SharedState>,
    Json(body): Json<SetWorkerMode>,
) -> Result<Json<Value>, ApiError> {
    if crate::settings::normalize_work_mode(&body.mode).is_none() {
        return Err(bad("режим должен быть posts, comments или both"));
    }
    let mode = crate::settings::update_work_mode(&state, &body.mode)
        .await
        .map_err(internal)?;
    Ok(Json(json!({
        "running": crate::settings::worker_running(&state),
        "mode": mode
    })))
}

pub async fn get_logs(Query(query): Query<HashMap<String, String>>) -> Json<Value> {
    let after = query
        .get("after")
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    let limit = query
        .get("limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(200)
        .clamp(1, 1000);
    Json(json!({ "entries": crate::logs::recent(after, limit) }))
}

pub async fn start_worker(State(state): State<SharedState>) -> Result<Json<Value>, ApiError> {
    crate::settings::update_worker_running(&state, true)
        .await
        .map_err(internal)?;
    Ok(Json(json!({ "running": true })))
}

pub async fn stop_worker(State(state): State<SharedState>) -> Result<Json<Value>, ApiError> {
    crate::settings::update_worker_running(&state, false)
        .await
        .map_err(internal)?;
    Ok(Json(json!({ "running": false })))
}

pub async fn update_settings(
    State(state): State<SharedState>,
    Json(body): Json<UpdateSettings>,
) -> Result<Json<Value>, ApiError> {
    if body.reset_after_secs < 0 {
        return Err(bad("интервал не может быть отрицательным"));
    }
    crate::settings::update_reset_secs(&state, body.reset_after_secs)
        .await
        .map_err(internal)?;
    Ok(Json(json!({ "reset_after_secs": body.reset_after_secs })))
}

fn machine_view(machine: &Machine) -> Value {
    let mut value = to_json(machine);
    let has_token = machine
        .access_token
        .as_deref()
        .map(|token| !token.trim().is_empty())
        .unwrap_or(false);
    let expired = machine
        .token_expires_at
        .map(|expires| expires < mongodb::bson::DateTime::now())
        .unwrap_or(false);
    let expires_at = machine
        .token_expires_at
        .and_then(|expires| chrono::DateTime::from_timestamp_millis(expires.timestamp_millis()))
        .map(|expires| expires.to_rfc3339());
    if let Some(object) = value.as_object_mut() {
        object.remove("access_token");
        object.remove("token_expires_at");
        object.remove("daily_day");
        object.remove("daily_completed");
        object.remove("recent_content_ids");
        object.insert("has_token".into(), Value::Bool(has_token));
        object.insert("token_expired".into(), Value::Bool(has_token && expired));
        object.insert(
            "token_expires_at".into(),
            expires_at.map(Value::String).unwrap_or(Value::Null),
        );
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

    let today = crate::tokens::day_key_gmt3();
    let views = machines
        .iter()
        .map(|machine| {
            let mut value = machine_view(machine);
            if let Some(object) = value.as_object_mut() {
                let completed_today = if machine.daily_day.as_deref() == Some(today.as_str()) {
                    machine.daily_completed
                } else {
                    0
                };
                object.insert("daily_limit".into(), json!(state.cfg.daily_post_limit));
                object.insert("completed_today".into(), json!(completed_today));
            }
            value
        })
        .collect();
    Ok(Json(views))
}

pub async fn create_machine(
    State(state): State<SharedState>,
    Json(body): Json<CreateMachine>,
) -> Result<Json<Value>, ApiError> {
    let access_token = body.access_token.trim().to_string();
    if access_token.is_empty() {
        return Err(bad("токен доступа обязателен"));
    }

    let id = ObjectId::new();
    let name = body
        .name
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("VK {}", &id.to_hex()[..8]));

    let machine = Machine {
        id,
        name,
        access_token: Some(access_token),
        token_expires_at: token_expiry(&state, body.expires_in),
        status: "offline".to_string(),
        vk_user_id: body.vk_user_id,
        screen_name: body.screen_name.filter(|value| !value.trim().is_empty()),
        last_seen_at: None,
        daily_day: None,
        daily_completed: 0,
        recent_content_ids: Vec::new(),
        current_assignment_id: None,
        completed: 0,
        failed: 0,
        created_at: chrono::Utc::now().to_rfc3339(),
    };

    if let Err(error) = state.machines.insert_one(&machine).await {
        if error.to_string().contains("11000") {
            return Err(conflict("этот токен доступа уже добавлен"));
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
        return Err(not_found("аккаунт не найден"));
    }

    let access_token = body.access_token.trim().to_string();
    if access_token.is_empty() {
        return Err(bad("токен доступа обязателен"));
    }

    let expires = token_expiry(&state, body.expires_in);
    let mut set = doc! {
        "access_token": access_token,
        "status": "offline"
    };
    if let Some(user_id) = body.vk_user_id {
        set.insert("vk_user_id", user_id);
    }
    if let Some(screen_name) = body.screen_name.filter(|value| !value.trim().is_empty()) {
        set.insert("screen_name", screen_name);
    }
    let mut update = doc! {};
    match expires {
        Some(expires) => {
            set.insert("token_expires_at", expires);
        }
        None => {
            // Explicit null means "no expiry" and is distinct from a legacy
            // document where the field is missing.
            set.insert("token_expires_at", mongodb::bson::Bson::Null);
        }
    }
    update.insert("$set", set);

    if let Err(error) = state.machines.update_one(doc! { "_id": id }, update).await {
        if error.to_string().contains("11000") {
            return Err(conflict("этот токен доступа уже добавлен"));
        }
        return Err(internal(error));
    }

    let machine = state
        .machines
        .find_one(doc! { "_id": id })
        .await
        .map_err(internal)?
        .ok_or_else(|| not_found("аккаунт не найден"))?;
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
        return Err(not_found("аккаунт не найден"));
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
    let mut filter = match query.get("status") {
        Some(status) if !status.is_empty() => doc! { "status": status },
        _ => doc! {},
    };
    if let Some(exclude) = query
        .get("exclude_status")
        .filter(|value| !value.is_empty())
    {
        filter.insert("status", doc! { "$ne": exclude });
    }
    let limit = query
        .get("limit")
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or(500)
        .max(0);
    let mut action = state
        .assignments
        .find(filter)
        .sort(doc! { "created_at": -1 });
    if limit > 0 {
        action = action.limit(limit);
    }
    let assignments: Vec<Assignment> = action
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
        return Err(not_found("задание не найдено"));
    };
    claim::release(&state, assignment.machine_id, id)
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn clear_assignments(State(state): State<SharedState>) -> Result<Json<Value>, ApiError> {
    let result = state
        .assignments
        .delete_many(doc! {
            "status": { "$in": ["completed", "failed", "expired", "cancelled"] }
        })
        .await
        .map_err(internal)?;
    Ok(Json(json!({ "deleted": result.deleted_count })))
}

pub async fn delete_assignment(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let result = state
        .assignments
        .delete_one(doc! { "_id": id, "status": { "$ne": "in_progress" } })
        .await
        .map_err(internal)?;
    if result.deleted_count == 0 {
        let exists = state
            .assignments
            .find_one(doc! { "_id": id })
            .await
            .map_err(internal)?
            .is_some();
        if exists {
            return Err(conflict("задание ещё выполняется"));
        }
        return Err(not_found("задание не найдено"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn stats(State(state): State<SharedState>) -> Result<Json<Value>, ApiError> {
    let groups: Vec<LinkGroup> = state
        .link_groups
        .find(doc! {})
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;
    let active_groups: Vec<String> = groups
        .iter()
        .filter(|group| group.active)
        .map(|group| group.name.clone())
        .collect();
    let mut available_filter = doc! { "status": "available" };
    if !groups.is_empty() {
        available_filter.insert("group", doc! { "$in": active_groups });
    }
    match crate::settings::current_work_mode(&state).as_str() {
        "posts" => {
            available_filter.insert("kind", DEFAULT_LINK_KIND);
        }
        "comments" => {
            available_filter.insert("kind", "comment");
        }
        _ => {}
    }
    let links_available = state
        .links
        .count_documents(available_filter)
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

pub async fn list_join_requests(
    State(state): State<SharedState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Json<Value>, ApiError> {
    let status = query
        .get("status")
        .filter(|value| !value.is_empty())
        .cloned()
        .unwrap_or_else(|| "pending".to_string());
    let requests: Vec<JoinRequest> = state
        .join_requests
        .find(doc! { "status": status })
        .sort(doc! { "created_at": 1 })
        .limit(100)
        .await
        .map_err(internal)?
        .try_collect()
        .await
        .map_err(internal)?;
    Ok(Json(to_json(&requests)))
}

pub async fn complete_join_request(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Json(body): Json<CompleteJoinRequest>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let status = if body.ok { "done" } else { "failed" };
    let result = state
        .join_requests
        .update_one(
            doc! { "_id": id, "status": { "$in": ["pending", "processing"] } },
            doc! {
                "$set": {
                    "status": status,
                    "error": body.error,
                    "joined": body.joined,
                    "updated_at": chrono::Utc::now().to_rfc3339()
                }
            },
        )
        .await
        .map_err(internal)?;
    if result.modified_count == 0 {
        let exists = state
            .join_requests
            .find_one(doc! { "_id": id })
            .await
            .map_err(internal)?
            .is_some();
        if !exists {
            return Err(not_found("запрос на подписку не найден"));
        }
    }
    Ok(StatusCode::NO_CONTENT)
}
