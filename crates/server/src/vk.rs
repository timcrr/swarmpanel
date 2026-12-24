use std::collections::HashMap;
use std::time::Duration;

use mongodb::bson::{doc, oid::ObjectId};
use reqwest::{
    multipart::{Form, Part},
    Body, Client,
};
use serde_json::{json, Value};
use swarm_shared::{ClaimResponse, ContentPayload, VideoAttachment};
use tokio_util::io::ReaderStream;

use crate::config::Config;
use crate::state::AppState;

/// Turn a reqwest error into something that includes the real transport cause
/// (DNS, TLS, connect, timeout) instead of just "error sending request". The
/// URL query is dropped so signed upload URLs do not end up in the logs.
fn describe_reqwest(error: reqwest::Error) -> String {
    let mut message = match error.url() {
        Some(url) => format!(
            "request failed: {}://{}{}",
            url.scheme(),
            url.host_str().unwrap_or_default(),
            url.path()
        ),
        None => error.to_string(),
    };
    let mut source = std::error::Error::source(&error);
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    if error.is_timeout() {
        message.push_str(" (timeout)");
    } else if error.is_connect() {
        message.push_str(" (connect failed)");
    }
    message
}

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    owner_id: i64,
    is_group: bool,
}

pub struct ExecuteMachine<'a> {
    pub id: ObjectId,
    pub name: &'a str,
    pub vk_user_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParsedTarget {
    Owner(i64),
    ScreenName(String),
}

pub fn parse_link(link: &str) -> Result<ParsedTarget, String> {
    let raw = link.trim();
    if raw.is_empty() {
        return Err("link is empty".into());
    }

    if let Some(value) = raw.strip_prefix("user:") {
        let id = value
            .trim()
            .parse::<i64>()
            .map_err(|_| "user: must be followed by a numeric id".to_string())?;
        return Ok(ParsedTarget::Owner(id));
    }
    if let Some(value) = raw.strip_prefix("group:") {
        let id = value
            .trim()
            .parse::<i64>()
            .map_err(|_| "group: must be followed by a numeric id".to_string())?;
        return Ok(ParsedTarget::Owner(-id.abs()));
    }

    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);

    let path = ["vk.com/", "vk.ru/", "m.vk.com/", "m.vk.ru/", "vk.me/"]
        .iter()
        .find_map(|prefix| rest.strip_prefix(prefix));

    let token = match path {
        Some(path) => path,
        None => rest,
    }
    .split(['?', '#', '/'])
    .next()
    .unwrap_or("")
    .trim();

    if token.is_empty() {
        return Err("link does not contain a VK screen name or id".into());
    }

    if let Ok(id) = token.parse::<i64>() {
        return Ok(ParsedTarget::Owner(id));
    }
    if let Some(value) = token.strip_prefix("id") {
        if let Ok(id) = value.parse::<i64>() {
            return Ok(ParsedTarget::Owner(id));
        }
    }
    if let Some(value) = token
        .strip_prefix("club")
        .or_else(|| token.strip_prefix("public"))
    {
        if let Ok(id) = value.parse::<i64>() {
            return Ok(ParsedTarget::Owner(-id.abs()));
        }
    }
    if token.starts_with("wall")
        || token.starts_with("photo")
        || token.starts_with("video")
        || token.starts_with("audio")
    {
        return Err("link must point to a profile or community, not an object".into());
    }

    Ok(ParsedTarget::ScreenName(token.to_string()))
}

async fn vk_call(
    client: &Client,
    cfg: &Config,
    token: &str,
    method: &str,
    mut params: HashMap<String, String>,
) -> Result<Value, String> {
    params.insert("access_token".to_string(), token.to_string());
    params.insert("v".to_string(), cfg.vk_api_version.clone());

    let response = client
        .post(format!(
            "{}/{}",
            cfg.vk_api_base.trim_end_matches('/'),
            method
        ))
        .form(&params)
        .send()
        .await
        .map_err(|e| format!("VK request failed: {}", describe_reqwest(e)))?;

    let json: Value = response
        .json()
        .await
        .map_err(|e| format!("invalid VK response: {e}"))?;

    if let Some(error) = json.get("error") {
        let code = error
            .get("error_code")
            .and_then(|v| v.as_i64())
            .unwrap_or_default();
        let message = error
            .get("error_msg")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown error");
        return Err(format!("VK error {code}: {message}"));
    }

    Ok(json.get("response").cloned().unwrap_or(Value::Null))
}

async fn resolve_target(
    client: &Client,
    cfg: &Config,
    token: &str,
    link: &str,
) -> Result<Target, String> {
    match parse_link(link)? {
        ParsedTarget::Owner(owner_id) => Ok(Target {
            owner_id,
            is_group: owner_id < 0,
        }),
        ParsedTarget::ScreenName(screen_name) => {
            let mut params = HashMap::new();
            params.insert("screen_name".to_string(), screen_name);
            let response = vk_call(client, cfg, token, "utils.resolveScreenName", params).await?;

            let object_id = response
                .get("object_id")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| "VK could not resolve this profile link".to_string())?;
            let kind = response.get("type").and_then(|v| v.as_str()).unwrap_or("");
            let is_group = kind == "group" || kind == "page";

            Ok(Target {
                owner_id: if is_group { -object_id } else { object_id },
                is_group,
            })
        }
    }
}

async fn media_path(state: &AppState, content_id: &str) -> Result<std::path::PathBuf, String> {
    let id = ObjectId::parse_str(content_id).map_err(|_| "invalid content id".to_string())?;
    let content = state
        .contents
        .find_one(doc! { "_id": id })
        .await
        .map_err(|e| format!("failed to load content: {e}"))?
        .ok_or_else(|| "content not found".to_string())?;
    let storage_path = content
        .storage_path
        .ok_or_else(|| "content has no media".to_string())?;
    Ok(std::path::Path::new(&state.cfg.upload_dir).join(storage_path))
}

async fn load_media(state: &AppState, content_id: &str) -> Result<Vec<u8>, String> {
    let path = media_path(state, content_id).await?;
    tokio::fs::read(&path)
        .await
        .map_err(|e| format!("failed to read media: {e}"))
}

fn snippet(body: &str) -> String {
    let one_line = body.replace(['\n', '\r'], " ");
    let trimmed = one_line.trim();
    if trimmed.chars().count() > 300 {
        format!("{}…", trimmed.chars().take(300).collect::<String>())
    } else {
        trimmed.to_string()
    }
}

async fn upload_wall_photo(
    client: &Client,
    cfg: &Config,
    token: &str,
    target: &Target,
    bytes: Vec<u8>,
    filename: Option<&str>,
    mime: &str,
) -> Result<String, String> {
    let max_attempts = cfg.upload_retries.max(1);
    let mut last_error = String::new();

    for attempt in 1..=max_attempts {
        let mut params = HashMap::new();
        if target.is_group {
            params.insert("group_id".to_string(), target.owner_id.abs().to_string());
        }
        let upload = vk_call(client, cfg, token, "photos.getWallUploadServer", params).await?;
        let upload_url = upload
            .get("upload_url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "VK did not return an upload URL".to_string())?;
        let upload_host = reqwest::Url::parse(upload_url)
            .ok()
            .and_then(|url| url.host_str().map(|host| host.to_string()))
            .unwrap_or_default();
        tracing::info!(
            host = %upload_host,
            bytes = bytes.len(),
            mime = %mime,
            attempt,
            "uploading photo to VK"
        );

        let part = Part::bytes(bytes.clone())
            .file_name(filename.unwrap_or("image").to_string())
            .mime_str(mime)
            .map_err(|e| format!("invalid image mime type: {e}"))?;
        let form = Form::new().part("photo", part);

        let response = match client
            .post(upload_url)
            .timeout(Duration::from_secs(cfg.upload_timeout_secs.max(60)))
            .multipart(form)
            .send()
            .await
        {
            Ok(response) => response,
            Err(error) => {
                let transient = error.is_connect() || error.is_timeout();
                last_error = format!("VK photo upload failed: {}", describe_reqwest(error));
                if !transient || attempt >= max_attempts {
                    return Err(last_error);
                }
                tracing::warn!(
                    attempt,
                    max_attempts,
                    error = %last_error,
                    "VK photo upload failed; retrying"
                );
                tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
                continue;
            }
        };

        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let body = response.text().await.unwrap_or_default();

        if !status.is_success() {
            last_error = format!("VK photo upload failed: HTTP {status}: {}", snippet(&body));
            let transient = status.is_server_error() || status.as_u16() == 429;
            if !transient || attempt >= max_attempts {
                return Err(last_error);
            }
            tracing::warn!(
                attempt,
                max_attempts,
                status = %status,
                body = %snippet(&body),
                "VK photo upload HTTP error; retrying"
            );
            tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
            continue;
        }

        let uploaded: Value = match serde_json::from_str(&body) {
            Ok(value) => value,
            Err(error) => {
                last_error = format!(
                    "invalid VK photo upload response: HTTP {status}, content-type={content_type}, body={}: {error}",
                    snippet(&body)
                );
                if attempt >= max_attempts {
                    return Err(last_error);
                }
                tracing::warn!(
                    attempt,
                    max_attempts,
                    body = %snippet(&body),
                    "invalid VK photo upload response; retrying with a fresh upload URL"
                );
                tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
                continue;
            }
        };

        let photo_value = uploaded.get("photo").cloned().unwrap_or(Value::Null);
        let photo = photo_value
            .as_str()
            .map(|v| v.to_string())
            .unwrap_or_else(|| photo_value.to_string());
        let server = uploaded
            .get("server")
            .map(|v| {
                v.as_i64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| v.to_string())
            })
            .unwrap_or_default();
        let hash = uploaded
            .get("hash")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        let mut save = HashMap::new();
        save.insert("photo".to_string(), photo);
        save.insert("server".to_string(), server);
        save.insert("hash".to_string(), hash);
        if target.is_group {
            save.insert("group_id".to_string(), target.owner_id.abs().to_string());
        } else {
            save.insert("user_id".to_string(), target.owner_id.to_string());
        }

        let saved = vk_call(client, cfg, token, "photos.saveWallPhoto", save).await?;
        let first = saved
            .get(0)
            .ok_or_else(|| "VK did not return a saved photo".to_string())?;
        let owner_id = first
            .get("owner_id")
            .and_then(|v| v.as_i64())
            .unwrap_or(target.owner_id);
        let id = first
            .get("id")
            .and_then(|v| v.as_i64())
            .ok_or_else(|| "saved photo has no id".to_string())?;

        return Ok(format!("photo{owner_id}_{id}"));
    }

    Err(last_error)
}

async fn upload_wall_video(
    state: &AppState,
    client: &Client,
    cfg: &Config,
    token: &str,
    target: &Target,
    content_id: &str,
    video: &VideoAttachment,
) -> Result<String, String> {
    let path = media_path(state, content_id).await?;

    let mut params = HashMap::new();
    if target.is_group {
        params.insert("group_id".to_string(), target.owner_id.abs().to_string());
    }
    params.insert(
        "name".to_string(),
        video
            .filename
            .clone()
            .unwrap_or_else(|| "video".to_string()),
    );
    params.insert("is_private".to_string(), "0".to_string());
    params.insert("wallpost".to_string(), "0".to_string());

    let saved = vk_call(client, cfg, token, "video.save", params).await?;
    let upload_url = saved
        .get("upload_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "VK did not return a video upload URL".to_string())?;
    let owner_id = saved
        .get("owner_id")
        .and_then(|v| v.as_i64())
        .unwrap_or(target.owner_id);
    let video_id = saved
        .get("video_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| "VK did not return a video id".to_string())?;

    let length = tokio::fs::metadata(&path)
        .await
        .map_err(|e| format!("failed to stat video: {e}"))?
        .len();

    let upload_host = reqwest::Url::parse(upload_url)
        .ok()
        .and_then(|url| url.host_str().map(|host| host.to_string()))
        .unwrap_or_default();
    tracing::info!(host = %upload_host, bytes = length, "uploading video to VK");

    let max_attempts = cfg.upload_retries.max(1);
    let mut attempt = 0;
    let response = loop {
        attempt += 1;
        let file = tokio::fs::File::open(&path)
            .await
            .map_err(|e| format!("failed to open video: {e}"))?;
        let part = Part::stream_with_length(Body::wrap_stream(ReaderStream::new(file)), length)
            .file_name(
                video
                    .filename
                    .clone()
                    .unwrap_or_else(|| "video.mp4".to_string()),
            )
            .mime_str(&video.mime)
            .map_err(|e| format!("invalid video mime type: {e}"))?;
        let form = Form::new().part("video_file", part);
        match client
            .post(upload_url)
            .timeout(Duration::from_secs(cfg.upload_timeout_secs.max(60)))
            .multipart(form)
            .send()
            .await
        {
            Ok(response) => break response,
            Err(error) => {
                let transient = error.is_connect() || error.is_timeout();
                let message = describe_reqwest(error);
                if !transient || attempt >= max_attempts {
                    return Err(format!("VK video upload failed: {message}"));
                }
                tracing::warn!(
                    attempt,
                    max_attempts,
                    error = %message,
                    "VK video upload failed; retrying"
                );
                tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
            }
        }
    };
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "VK video upload failed: HTTP {status}: {}",
            body.chars().take(300).collect::<String>()
        ));
    }
    let lower = body.to_ascii_lowercase();
    if lower.contains("<error") || lower.contains("\"error\"") {
        return Err(format!(
            "VK video upload failed: {}",
            body.chars().take(300).collect::<String>()
        ));
    }

    Ok(format!("video{owner_id}_{video_id}"))
}

async fn wall_post(
    client: &Client,
    cfg: &Config,
    token: &str,
    target: &Target,
    message: Option<&str>,
    attachments: Option<&str>,
    post_as_group: bool,
) -> Result<Value, String> {
    let mut params = HashMap::new();
    params.insert("owner_id".to_string(), target.owner_id.to_string());
    if let Some(message) = message.filter(|value| !value.trim().is_empty()) {
        params.insert("message".to_string(), message.to_string());
    }
    if let Some(attachments) = attachments {
        params.insert("attachments".to_string(), attachments.to_string());
    }
    if target.is_group && post_as_group {
        params.insert("from_group".to_string(), "1".to_string());
    }

    let response = vk_call(client, cfg, token, "wall.post", params).await?;
    let post_id = response.get("post_id").cloned().unwrap_or(Value::Null);
    Ok(json!({
        "owner_id": target.owner_id,
        "post_id": post_id,
        "url": format!(
            "https://vk.com/wall{}_{}",
            target.owner_id,
            post_id.as_i64().unwrap_or_default()
        ),
    }))
}

struct LatestWallPost {
    id: i64,
    can_comment: bool,
}

async fn latest_wall_post(
    client: &Client,
    cfg: &Config,
    token: &str,
    target: &Target,
) -> Result<Option<LatestWallPost>, String> {
    let mut params = HashMap::new();
    params.insert("owner_id".to_string(), target.owner_id.to_string());
    params.insert("count".to_string(), "10".to_string());
    let response = vk_call(client, cfg, token, "wall.get", params).await?;
    Ok(response
        .get("items")
        .and_then(|items| items.as_array())
        .and_then(|items| {
            items
                .iter()
                .filter(|post| {
                    post.get("is_pinned")
                        .and_then(|value| value.as_i64())
                        .unwrap_or(0)
                        != 1
                })
                .max_by_key(|post| {
                    post.get("date")
                        .and_then(|value| value.as_i64())
                        .unwrap_or(0)
                })
                .and_then(|post| {
                    let id = post.get("id").and_then(|value| value.as_i64())?;
                    let can_comment = post
                        .get("comments")
                        .and_then(|comments| comments.get("can_post"))
                        .and_then(|value| value.as_i64())
                        .map(|value| value != 0)
                        .unwrap_or(true);
                    Some(LatestWallPost { id, can_comment })
                })
        }))
}

async fn wall_create_comment(
    client: &Client,
    cfg: &Config,
    token: &str,
    target: &Target,
    post_id: i64,
    message: Option<&str>,
    attachments: Option<&str>,
    post_as_group: bool,
) -> Result<Value, String> {
    let mut params = HashMap::new();
    params.insert("owner_id".to_string(), target.owner_id.to_string());
    params.insert("post_id".to_string(), post_id.to_string());
    if let Some(message) = message.filter(|value| !value.trim().is_empty()) {
        params.insert("message".to_string(), message.to_string());
    }
    if let Some(attachments) = attachments {
        params.insert("attachments".to_string(), attachments.to_string());
    }
    if target.is_group && post_as_group {
        params.insert("from_group".to_string(), "1".to_string());
    }

    let response = vk_call(client, cfg, token, "wall.createComment", params).await?;
    let comment_id = response
        .get("comment_id")
        .cloned()
        .unwrap_or_else(|| response.clone());
    let comment_id_value = comment_id
        .as_i64()
        .or_else(|| comment_id.as_str().and_then(|value| value.parse().ok()))
        .unwrap_or(0);
    if comment_id_value <= 0 {
        return Err(
            "VK did not return a valid comment id; the comment was not published".to_string(),
        );
    }
    Ok(json!({
        "owner_id": target.owner_id,
        "post_id": post_id,
        "comment_id": comment_id_value,
        "url": format!(
            "https://vk.com/wall{}_{}?reply={}",
            target.owner_id,
            post_id,
            comment_id_value
        ),
    }))
}

async fn comment_exists(
    client: &Client,
    cfg: &Config,
    token: &str,
    target: &Target,
    post_id: i64,
    comment_id: i64,
) -> Result<bool, String> {
    let mut params = HashMap::new();
    params.insert("owner_id".to_string(), target.owner_id.to_string());
    params.insert("post_id".to_string(), post_id.to_string());
    params.insert("count".to_string(), "100".to_string());
    params.insert("sort".to_string(), "1".to_string());
    let response = vk_call(client, cfg, token, "wall.getComments", params).await?;
    Ok(response
        .get("items")
        .and_then(|items| items.as_array())
        .map(|items| {
            items
                .iter()
                .any(|comment| comment.get("id").and_then(|id| id.as_i64()) == Some(comment_id))
        })
        .unwrap_or(false))
}

async fn leave_group(
    client: &Client,
    cfg: &Config,
    token: &str,
    group_id: i64,
) -> Result<(), String> {
    let mut params = HashMap::new();
    params.insert("group_id".to_string(), group_id.to_string());
    vk_call(client, cfg, token, "groups.leave", params)
        .await
        .map(|_| ())
}

async fn group_membership(
    client: &Client,
    cfg: &Config,
    token: &str,
    group_id: i64,
    user_id: Option<i64>,
) -> Result<bool, String> {
    let mut params = HashMap::new();
    params.insert("group_id".to_string(), group_id.to_string());
    if let Some(user_id) = user_id {
        params.insert("user_id".to_string(), user_id.to_string());
    }
    let response = vk_call(client, cfg, token, "groups.isMember", params).await?;
    Ok(response
        .get("member")
        .and_then(|value| value.as_i64())
        .unwrap_or(0)
        == 1)
}

async fn group_membership_retry(
    client: &Client,
    cfg: &Config,
    token: &str,
    group_id: i64,
    user_id: Option<i64>,
) -> Result<bool, String> {
    let mut last_error = None;
    for attempt in 1..=5 {
        match group_membership(client, cfg, token, group_id, user_id).await {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(error) => last_error = Some(error),
        }
        if attempt < 5 {
            tokio::time::sleep(Duration::from_secs(2 * attempt as u64)).await;
        }
    }
    match last_error {
        Some(error) => Err(error),
        None => Ok(false),
    }
}

#[derive(Debug, Clone, Copy)]
struct GroupPermissions {
    is_admin: bool,
    is_member: Option<bool>,
    can_post: Option<bool>,
}

async fn group_permissions(
    client: &Client,
    cfg: &Config,
    token: &str,
    group_id: i64,
) -> Result<GroupPermissions, String> {
    let mut params = HashMap::new();
    params.insert("group_id".to_string(), group_id.to_string());
    params.insert(
        "fields".to_string(),
        "is_admin,is_member,can_post".to_string(),
    );
    let response = vk_call(client, cfg, token, "groups.getById", params).await?;
    let group = response.get(0).unwrap_or(&response);
    Ok(GroupPermissions {
        is_admin: group
            .get("is_admin")
            .and_then(|value| value.as_i64())
            .unwrap_or(0)
            == 1,
        is_member: group
            .get("is_member")
            .and_then(|value| value.as_i64())
            .map(|value| value == 1),
        can_post: group
            .get("can_post")
            .and_then(|value| value.as_i64())
            .map(|value| value == 1),
    })
}

async fn request_browser_join(
    state: &AppState,
    cfg: &Config,
    machine_id: ObjectId,
    machine_name: &str,
    group_id: i64,
    group_url: &str,
) -> Result<bool, String> {
    if cfg.join_browser_timeout_secs == 0 {
        return Err(
            "membership is not confirmed and browser join is disabled (JOIN_BROWSER_TIMEOUT_SECS=0)"
                .to_string(),
        );
    }

    let existing = state
        .join_requests
        .find_one(doc! {
            "machine_id": machine_id,
            "group_id": group_id,
            "status": { "$in": ["pending", "processing"] }
        })
        .await
        .map_err(|error| format!("failed to look up join request: {error}"))?;

    let request_id = if let Some(request) = existing {
        request.id
    } else {
        let id = ObjectId::new();
        let now = chrono::Utc::now().to_rfc3339();
        let request = crate::models::JoinRequest {
            id,
            machine_id,
            machine_name: machine_name.to_string(),
            group_id,
            group_url: group_url.to_string(),
            status: "pending".to_string(),
            error: None,
            joined: None,
            created_at: now.clone(),
            updated_at: now,
        };
        state
            .join_requests
            .insert_one(&request)
            .await
            .map_err(|error| format!("failed to create join request: {error}"))?;
        id
    };

    tracing::info!(
        machine = %machine_name,
        group_id,
        "waiting for browser join (start `refresher joins`)"
    );

    let deadline =
        std::time::Instant::now() + Duration::from_secs(cfg.join_browser_timeout_secs.max(1));
    loop {
        let request = state
            .join_requests
            .find_one(doc! { "_id": request_id })
            .await
            .map_err(|error| format!("failed to poll join request: {error}"))?;
        let Some(request) = request else {
            return Err("join request disappeared".to_string());
        };
        match request.status.as_str() {
            "done" => return Ok(request.joined.unwrap_or(false)),
            "failed" => {
                return Err(request
                    .error
                    .unwrap_or_else(|| "browser join failed".to_string()))
            }
            _ => {}
        }
        if std::time::Instant::now() >= deadline {
            let _ = state
                .join_requests
                .update_one(
                    doc! { "_id": request_id },
                    doc! {
                        "$set": {
                            "status": "failed",
                            "error": "timeout waiting for browser join",
                            "updated_at": chrono::Utc::now().to_rfc3339()
                        }
                    },
                )
                .await;
            return Err(
                "timeout waiting for browser join; start `node src/main.js joins` or the refresher daemon"
                    .to_string(),
            );
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

struct GroupJoinContext<'a> {
    state: &'a AppState,
    client: &'a Client,
    cfg: &'a Config,
    token: &'a str,
    machine_id: ObjectId,
    machine_name: &'a str,
    machine_vk_user_id: Option<i64>,
    group_url: &'a str,
}

async fn browser_join_and_confirm(
    ctx: &GroupJoinContext<'_>,
    group_id: i64,
    user_id: Option<i64>,
) -> Result<bool, String> {
    let joined = request_browser_join(
        ctx.state,
        ctx.cfg,
        ctx.machine_id,
        ctx.machine_name,
        group_id,
        ctx.group_url,
    )
    .await?;
    match group_membership_retry(ctx.client, ctx.cfg, ctx.token, group_id, user_id).await {
        Ok(true) => Ok(joined),
        Ok(false) => {
            let online = ctx
                .client
                .head("http://cp.cloudflare.com/generate_204")
                .timeout(std::time::Duration::from_secs(5))
                .send()
                .await
                .is_ok();
            tracing::info!(
                group_id,
                online,
                "browser page reports membership, but groups.isMember says no yet; continuing (VK lag or public page)"
            );
            Ok(joined)
        }
        Err(error) => {
            tracing::info!(
                group_id,
                error = %error,
                "could not verify membership via API after browser join; continuing"
            );
            Ok(joined)
        }
    }
}

async fn ensure_group_membership(
    ctx: &GroupJoinContext<'_>,
    target: &Target,
) -> Result<bool, String> {
    let group_id = target.owner_id.abs();
    let user_id = vk_call(ctx.client, ctx.cfg, ctx.token, "users.get", HashMap::new())
        .await
        .ok()
        .and_then(|response| response.get(0).cloned())
        .and_then(|user| user.get("id").and_then(|value| value.as_i64()));

    if let (Some(token_user_id), Some(machine_user_id)) = (user_id, ctx.machine_vk_user_id) {
        if token_user_id != machine_user_id {
            return Err(format!(
                "token belongs to VK user {token_user_id}, but account {} is linked to VK user {machine_user_id}; replace the token or re-login",
                ctx.machine_name
            ));
        }
    }
    tracing::info!(
        machine = %ctx.machine_name,
        token_user_id = ?user_id,
        group_id,
        "checking VK community membership"
    );

    if let Ok(true) = group_membership(ctx.client, ctx.cfg, ctx.token, group_id, user_id).await {
        return Ok(false);
    }

    let mut join = HashMap::new();
    join.insert("group_id".to_string(), group_id.to_string());
    match vk_call(ctx.client, ctx.cfg, ctx.token, "groups.join", join).await {
        Ok(_) => {
            tracing::info!(group_id, "joined VK community via API before posting");
            if let Ok(true) =
                group_membership_retry(ctx.client, ctx.cfg, ctx.token, group_id, user_id).await
            {
                return Ok(true);
            }
            browser_join_and_confirm(ctx, group_id, user_id).await
        }
        Err(error) => {
            if let Ok(true) =
                group_membership(ctx.client, ctx.cfg, ctx.token, group_id, user_id).await
            {
                return Ok(false);
            }
            match browser_join_and_confirm(ctx, group_id, user_id).await {
                Ok(joined) => Ok(joined),
                Err(browser_error) => Err(format!(
                    "could not join VK community {group_id} (token needs 'groups' scope): {error}; {browser_error}"
                )),
            }
        }
    }
}

fn join_post_delay_secs(cfg: &Config) -> u64 {
    let min = cfg.join_post_min_delay_secs;
    let max = cfg.join_post_max_delay_secs.max(min);
    let span = max - min + 1;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos() as u64)
        .unwrap_or(0);
    min + (nanos % span)
}

async fn prepare_content<'a>(
    state: &AppState,
    client: &Client,
    cfg: &Config,
    token: &str,
    target: &Target,
    claim: &'a ClaimResponse,
) -> Result<(&'a str, Option<String>), String> {
    match &claim.content {
        ContentPayload::Text {
            id,
            text,
            image,
            video,
        } => {
            let attachment = if let Some(video) = video {
                Some(upload_wall_video(state, client, cfg, token, target, id, video).await?)
            } else if let Some(image) = image {
                let bytes = load_media(state, id).await?;
                Some(
                    upload_wall_photo(
                        client,
                        cfg,
                        token,
                        target,
                        bytes,
                        image.filename.as_deref(),
                        &image.mime,
                    )
                    .await?,
                )
            } else {
                None
            };
            Ok((text.as_str(), attachment))
        }
    }
}

pub async fn execute(
    state: &AppState,
    client: &Client,
    cfg: &Config,
    token: &str,
    machine: ExecuteMachine<'_>,
    claim: &ClaimResponse,
) -> Result<Value, String> {
    let target = resolve_target(client, cfg, token, &claim.url).await?;
    tracing::info!(
        owner_id = target.owner_id,
        is_group = target.is_group,
        kind = %claim.kind,
        "resolved VK target"
    );

    if claim.kind == "comment" {
        let (text, attachment) = prepare_content(state, client, cfg, token, &target, claim).await?;
        let post_as_group = if target.is_group {
            group_permissions(client, cfg, token, target.owner_id.abs())
                .await
                .map(|permissions| permissions.is_admin)
                .unwrap_or(false)
        } else {
            false
        };
        let latest = latest_wall_post(client, cfg, token, &target)
            .await?
            .ok_or_else(|| "no posts on the wall to comment".to_string())?;
        if !latest.can_comment {
            return Err("comments are disabled on the latest post".to_string());
        }
        let comment = wall_create_comment(
            client,
            cfg,
            token,
            &target,
            latest.id,
            Some(text),
            attachment.as_deref(),
            post_as_group,
        )
        .await?;
        let comment_id = comment
            .get("comment_id")
            .and_then(|value| value.as_i64())
            .unwrap_or_default();
        if cfg.comment_verify_delay_secs > 0 {
            tokio::time::sleep(Duration::from_secs(cfg.comment_verify_delay_secs)).await;
            match comment_exists(client, cfg, token, &target, latest.id, comment_id).await {
                Ok(true) => {}
                Ok(false) => {
                    return Err(
                        "comment was not published (deleted or hidden after verification)"
                            .to_string(),
                    )
                }
                Err(error) => tracing::warn!(
                    owner_id = target.owner_id,
                    post_id = latest.id,
                    comment_id,
                    error = %error,
                    "could not verify the comment; keeping it as published"
                ),
            }
        }
        tracing::info!(
            owner_id = target.owner_id,
            post_id = latest.id,
            comment_id,
            "commented the latest VK post"
        );
        return Ok(comment);
    }

    let mut joined_now = false;
    let mut post_as_group = false;
    if target.is_group {
        let group_id = target.owner_id.abs();
        let group_url = format!("https://vk.com/club{group_id}");
        let ctx = GroupJoinContext {
            state,
            client,
            cfg,
            token,
            machine_id: machine.id,
            machine_name: machine.name,
            machine_vk_user_id: machine.vk_user_id,
            group_url: &group_url,
        };
        let joined = ensure_group_membership(&ctx, &target).await?;
        joined_now = joined;
        if joined {
            let seconds = join_post_delay_secs(cfg);
            if seconds > 0 {
                tracing::info!(seconds, "waiting before posting after joining VK community");
                tokio::time::sleep(Duration::from_secs(seconds)).await;
            }
        }
        match group_permissions(client, cfg, token, group_id).await {
            Ok(permissions) => {
                tracing::info!(
                    is_admin = permissions.is_admin,
                    is_member = ?permissions.is_member,
                    can_post = ?permissions.can_post,
                    "VK community permissions"
                );
                post_as_group = permissions.is_admin;
                if permissions.can_post == Some(false) {
                    let message = format!(
                        "account {} has no direct posting rights in community {group_id}; VK will place the post in suggested posts",
                        machine.name
                    );
                    if cfg.group_post_require_permission {
                        return Err(message);
                    }
                    tracing::warn!(group_id, "{}", message);
                }
            }
            Err(error) => {
                tracing::warn!(
                    group_id,
                    error = %error,
                    "failed to read VK community permissions; posting as user"
                );
            }
        }
        tracing::info!(group_id, post_as_group, "posting to VK community");
    }

    let (text, attachment) = prepare_content(state, client, cfg, token, &target, claim).await?;
    let result = wall_post(
        client,
        cfg,
        token,
        &target,
        Some(text),
        attachment.as_deref(),
        post_as_group,
    )
    .await?;

    if target.is_group && joined_now && cfg.leave_group_after_post {
        let group_id = target.owner_id.abs();
        match leave_group(client, cfg, token, group_id).await {
            Ok(()) => tracing::info!(group_id, "left VK community after posting"),
            Err(error) => tracing::warn!(
                group_id,
                error = %error,
                "failed to leave VK community after posting (token may lack groups scope)"
            ),
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vk_profile_urls() {
        assert_eq!(
            parse_link("https://vk.ru/goboblin").unwrap(),
            ParsedTarget::ScreenName("goboblin".into())
        );
        assert_eq!(
            parse_link("https://vk.com/id12345").unwrap(),
            ParsedTarget::Owner(12345)
        );
        assert_eq!(
            parse_link("https://vk.com/club42").unwrap(),
            ParsedTarget::Owner(-42)
        );
        assert_eq!(
            parse_link("https://vk.com/public42").unwrap(),
            ParsedTarget::Owner(-42)
        );
        assert_eq!(
            parse_link("https://vk.com/goboblin?w=wall1_2").unwrap(),
            ParsedTarget::ScreenName("goboblin".into())
        );
    }

    #[test]
    fn parses_owner_forms() {
        assert_eq!(parse_link("12345").unwrap(), ParsedTarget::Owner(12345));
        assert_eq!(parse_link("-12345").unwrap(), ParsedTarget::Owner(-12345));
        assert_eq!(
            parse_link("user:12345").unwrap(),
            ParsedTarget::Owner(12345)
        );
        assert_eq!(
            parse_link("group:12345").unwrap(),
            ParsedTarget::Owner(-12345)
        );
    }

    #[test]
    fn rejects_object_links() {
        assert!(parse_link("https://vk.com/wall-1_2").is_err());
        assert!(parse_link("").is_err());
    }
}
