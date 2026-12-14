use std::{
    collections::HashMap,
    env,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use reqwest::{
    multipart::{Form, Part},
    Client,
};
use serde_json::{json, Value};
use swarm_shared::{ClaimResponse, ContentPayload};
use tracing_subscriber::EnvFilter;

#[derive(Clone, Debug)]
struct Config {
    panel_url: String,
    vk_access_token: String,
    poll_secs: u64,
    heartbeat_secs: u64,
    request_timeout_secs: u64,
    vk_api_base: String,
    vk_api_version: String,
    concurrency: usize,
    join_post_min_delay_secs: u64,
    join_post_max_delay_secs: u64,
    comment_verify_delay_secs: u64,
}

impl Config {
    fn from_env() -> anyhow::Result<Self> {
        let _ = dotenvy::dotenv();
        let panel_url = env::var("PANEL_URL").unwrap_or_else(|_| "http://localhost:8080".into());
        let vk_access_token = env::var("VK_ACCESS_TOKEN")
            .map_err(|_| anyhow::anyhow!("VK_ACCESS_TOKEN is required"))?;
        Ok(Self {
            panel_url: panel_url.trim_end_matches('/').to_string(),
            vk_access_token,
            poll_secs: env::var("POLL_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(3),
            heartbeat_secs: env::var("HEARTBEAT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            request_timeout_secs: env::var("REQUEST_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(30),
            vk_api_base: env::var("VK_API_BASE")
                .unwrap_or_else(|_| "https://api.vk.com/method".into()),
            vk_api_version: env::var("VK_API_VERSION").unwrap_or_else(|_| "5.199".into()),
            concurrency: env::var("AGENT_CONCURRENCY")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(4)
                .max(1),
            join_post_min_delay_secs: env::var("JOIN_POST_MIN_DELAY_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(10),
            join_post_max_delay_secs: env::var("JOIN_POST_MAX_DELAY_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(15),
            comment_verify_delay_secs: env::var("COMMENT_VERIFY_DELAY_SECS")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(20),
        })
    }
}

async fn claim(client: &Client, cfg: &Config) -> anyhow::Result<Option<ClaimResponse>> {
    let response = client
        .post(format!("{}/api/agent/claim", cfg.panel_url))
        .bearer_auth(&cfg.vk_access_token)
        .send()
        .await?;

    if response.status() == reqwest::StatusCode::NO_CONTENT {
        return Ok(None);
    }
    if !response.status().is_success() {
        anyhow::bail!("claim failed with status {}", response.status());
    }
    Ok(Some(response.json::<ClaimResponse>().await?))
}

#[derive(Debug, Clone, PartialEq)]
struct Target {
    owner_id: i64,
    is_group: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum ParsedTarget {
    Owner(i64),
    ScreenName(String),
}

fn parse_link(link: &str) -> Result<ParsedTarget, String> {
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
    method: &str,
    mut params: HashMap<String, String>,
) -> Result<Value, String> {
    params.insert("access_token".to_string(), cfg.vk_access_token.clone());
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
        .map_err(|e| format!("VK request failed: {e}"))?;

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

async fn resolve_target(client: &Client, cfg: &Config, link: &str) -> Result<Target, String> {
    match parse_link(link)? {
        ParsedTarget::Owner(owner_id) => Ok(Target {
            owner_id,
            is_group: owner_id < 0,
        }),
        ParsedTarget::ScreenName(screen_name) => {
            let mut params = HashMap::new();
            params.insert("screen_name".to_string(), screen_name);
            let response = vk_call(client, cfg, "utils.resolveScreenName", params).await?;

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

async fn download_media(client: &Client, cfg: &Config, media_url: &str) -> Result<Vec<u8>, String> {
    let response = client
        .get(format!("{}{}", cfg.panel_url, media_url))
        .bearer_auth(&cfg.vk_access_token)
        .send()
        .await
        .map_err(|e| format!("failed to download media: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "media download failed with status {}",
            response.status()
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("failed to read media bytes: {e}"))?;
    Ok(bytes.to_vec())
}

async fn upload_wall_photo(
    client: &Client,
    cfg: &Config,
    target: &Target,
    bytes: Vec<u8>,
    filename: Option<&str>,
    mime: &str,
) -> Result<String, String> {
    let mut params = HashMap::new();
    if target.is_group {
        params.insert("group_id".to_string(), target.owner_id.abs().to_string());
    }
    let upload = vk_call(client, cfg, "photos.getWallUploadServer", params).await?;
    let upload_url = upload
        .get("upload_url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "VK did not return an upload URL".to_string())?;

    let part = Part::bytes(bytes)
        .file_name(filename.unwrap_or("image").to_string())
        .mime_str(mime)
        .map_err(|e| format!("invalid image mime type: {e}"))?;
    let form = Form::new().part("photo", part);

    let upload_response = client
        .post(upload_url)
        .multipart(form)
        .send()
        .await
        .map_err(|e| format!("VK photo upload failed: {e}"))?;
    let uploaded: Value = upload_response
        .json()
        .await
        .map_err(|e| format!("invalid VK upload response: {e}"))?;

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

    let saved = vk_call(client, cfg, "photos.saveWallPhoto", save).await?;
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

    Ok(format!("photo{owner_id}_{id}"))
}

async fn wall_post(
    client: &Client,
    cfg: &Config,
    target: &Target,
    message: Option<&str>,
    attachments: Option<&str>,
) -> Result<Value, String> {
    let mut params = HashMap::new();
    params.insert("owner_id".to_string(), target.owner_id.to_string());
    if let Some(message) = message.filter(|value| !value.trim().is_empty()) {
        params.insert("message".to_string(), message.to_string());
    }
    if let Some(attachments) = attachments {
        params.insert("attachments".to_string(), attachments.to_string());
    }
    if target.is_group {
        params.insert("from_group".to_string(), "1".to_string());
    }

    let response = vk_call(client, cfg, "wall.post", params).await?;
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
    target: &Target,
) -> Result<Option<LatestWallPost>, String> {
    let mut params = HashMap::new();
    params.insert("owner_id".to_string(), target.owner_id.to_string());
    params.insert("count".to_string(), "10".to_string());
    let response = vk_call(client, cfg, "wall.get", params).await?;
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

async fn comment_exists(
    client: &Client,
    cfg: &Config,
    target: &Target,
    post_id: i64,
    comment_id: i64,
) -> Result<bool, String> {
    let mut params = HashMap::new();
    params.insert("owner_id".to_string(), target.owner_id.to_string());
    params.insert("post_id".to_string(), post_id.to_string());
    params.insert("count".to_string(), "100".to_string());
    params.insert("sort".to_string(), "1".to_string());
    let response = vk_call(client, cfg, "wall.getComments", params).await?;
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

async fn wall_create_comment(
    client: &Client,
    cfg: &Config,
    target: &Target,
    post_id: i64,
    message: Option<&str>,
    attachments: Option<&str>,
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
    if target.is_group {
        params.insert("from_group".to_string(), "1".to_string());
    }

    let response = vk_call(client, cfg, "wall.createComment", params).await?;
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

async fn ensure_group_membership(
    client: &Client,
    cfg: &Config,
    target: &Target,
) -> Result<bool, String> {
    let group_id = target.owner_id.abs().to_string();
    let user_id = vk_call(client, cfg, "users.get", HashMap::new())
        .await
        .ok()
        .and_then(|response| response.get(0).cloned())
        .and_then(|user| user.get("id").and_then(|value| value.as_i64()));

    let mut check = HashMap::new();
    check.insert("group_id".to_string(), group_id.clone());
    if let Some(user_id) = user_id {
        check.insert("user_id".to_string(), user_id.to_string());
    }

    if let Ok(response) = vk_call(client, cfg, "groups.isMember", check.clone()).await {
        if response
            .get("member")
            .and_then(|value| value.as_i64())
            .unwrap_or(0)
            == 1
        {
            return Ok(false);
        }
    }

    let mut join = HashMap::new();
    join.insert("group_id".to_string(), group_id.clone());
    match vk_call(client, cfg, "groups.join", join).await {
        Ok(_) => {
            tracing::info!(group_id = %group_id, "joined VK community before posting");
            if let Ok(response) = vk_call(client, cfg, "groups.isMember", check).await {
                if response
                    .get("member")
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0)
                    != 1
                {
                    tracing::warn!(
                        group_id = %group_id,
                        "VK community membership not confirmed (request pending or restricted)"
                    );
                }
            }
            Ok(true)
        }
        Err(error) => {
            let mut check_again = HashMap::new();
            check_again.insert("group_id".to_string(), group_id.clone());
            if let Some(user_id) = user_id {
                check_again.insert("user_id".to_string(), user_id.to_string());
            }
            if let Ok(response) = vk_call(client, cfg, "groups.isMember", check_again).await {
                if response
                    .get("member")
                    .and_then(|value| value.as_i64())
                    .unwrap_or(0)
                    == 1
                {
                    return Ok(false);
                }
            }
            Err(format!(
                "could not join VK community {group_id} (token needs 'groups' scope): {error}"
            ))
        }
    }
}

fn join_post_delay_secs(cfg: &Config) -> u64 {
    let min = cfg.join_post_min_delay_secs;
    let max = cfg.join_post_max_delay_secs.max(min);
    let span = max - min + 1;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.subsec_nanos() as u64)
        .unwrap_or(0);
    min + (nanos % span)
}

async fn prepare_content<'a>(
    client: &Client,
    cfg: &Config,
    target: &Target,
    claim: &'a ClaimResponse,
) -> Result<(&'a str, Option<String>), String> {
    match &claim.content {
        ContentPayload::Text {
            text, image, video, ..
        } => {
            if video.is_some() {
                return Err(
                    "external swarm-agent does not support video content; use the server worker"
                        .to_string(),
                );
            }
            let attachment = if let Some(image) = image {
                let bytes = download_media(client, cfg, &image.media_url).await?;
                Some(
                    upload_wall_photo(
                        client,
                        cfg,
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

async fn execute(client: &Client, cfg: &Config, claim: &ClaimResponse) -> Result<Value, String> {
    let target = resolve_target(client, cfg, &claim.url).await?;
    tracing::info!(
        owner_id = target.owner_id,
        is_group = target.is_group,
        kind = %claim.kind,
        "resolved VK target"
    );

    if claim.kind == "comment" {
        let (text, attachment) = prepare_content(client, cfg, &target, claim).await?;
        let latest = latest_wall_post(client, cfg, &target)
            .await?
            .ok_or_else(|| "no posts on the wall to comment".to_string())?;
        if !latest.can_comment {
            return Err("comments are disabled on the latest post".to_string());
        }
        let comment = wall_create_comment(
            client,
            cfg,
            &target,
            latest.id,
            Some(text),
            attachment.as_deref(),
        )
        .await?;
        let comment_id = comment
            .get("comment_id")
            .and_then(|value| value.as_i64())
            .unwrap_or_default();
        if cfg.comment_verify_delay_secs > 0 {
            tokio::time::sleep(Duration::from_secs(cfg.comment_verify_delay_secs)).await;
            match comment_exists(client, cfg, &target, latest.id, comment_id).await {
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

    if target.is_group {
        let joined = ensure_group_membership(client, cfg, &target).await?;
        if joined {
            let seconds = join_post_delay_secs(cfg);
            if seconds > 0 {
                tracing::info!(seconds, "waiting before posting after joining VK community");
                tokio::time::sleep(Duration::from_secs(seconds)).await;
            }
        }
    }

    let (text, attachment) = prepare_content(client, cfg, &target, claim).await?;
    wall_post(client, cfg, &target, Some(text), attachment.as_deref()).await
}

async fn report_complete(
    client: &Client,
    cfg: &Config,
    assignment_id: &str,
    result: Value,
) -> anyhow::Result<()> {
    let response = client
        .post(format!(
            "{}/api/agent/assignments/{}/complete",
            cfg.panel_url, assignment_id
        ))
        .bearer_auth(&cfg.vk_access_token)
        .json(&json!({ "result": result }))
        .send()
        .await?;
    if !response.status().is_success() {
        tracing::warn!(status = %response.status(), "failed to report completion");
    }
    Ok(())
}

async fn report_failure(
    client: &Client,
    cfg: &Config,
    assignment_id: &str,
    error: String,
) -> anyhow::Result<()> {
    let response = client
        .post(format!(
            "{}/api/agent/assignments/{}/fail",
            cfg.panel_url, assignment_id
        ))
        .bearer_auth(&cfg.vk_access_token)
        .json(&json!({ "error": error, "retry": true }))
        .send()
        .await?;
    if !response.status().is_success() {
        tracing::warn!(status = %response.status(), "failed to report failure");
    }
    Ok(())
}

fn spawn_heartbeat(client: Client, cfg: Config) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(cfg.heartbeat_secs.max(5)));
        loop {
            ticker.tick().await;
            let result = client
                .post(format!("{}/api/agent/heartbeat", cfg.panel_url))
                .bearer_auth(&cfg.vk_access_token)
                .send()
                .await;
            if let Err(error) = result {
                tracing::warn!(error = %error, "heartbeat failed");
            }
        }
    });
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cfg = Config::from_env()?;
    let client = Client::builder()
        .timeout(Duration::from_secs(cfg.request_timeout_secs))
        .build()?;

    tracing::info!(
        panel = %cfg.panel_url,
        vk = %cfg.vk_api_base,
        concurrency = cfg.concurrency,
        "swarm agent started"
    );
    spawn_heartbeat(client.clone(), cfg.clone());

    let slots = Arc::new(tokio::sync::Semaphore::new(cfg.concurrency));

    loop {
        let permit = slots
            .clone()
            .acquire_owned()
            .await
            .expect("semaphore closed");

        match claim(&client, &cfg).await {
            Ok(Some(work)) => {
                tracing::info!(
                    assignment = %work.assignment_id,
                    link = %work.url,
                    "claimed work"
                );
                let client = client.clone();
                let cfg = cfg.clone();
                tokio::spawn(async move {
                    match execute(&client, &cfg, &work).await {
                        Ok(result) => {
                            if let Err(error) =
                                report_complete(&client, &cfg, &work.assignment_id, result).await
                            {
                                tracing::warn!(error = %error, "failed to report completion");
                            }
                        }
                        Err(error) => {
                            tracing::warn!(assignment = %work.assignment_id, error = %error, "work failed");
                            if let Err(report_error) =
                                report_failure(&client, &cfg, &work.assignment_id, error).await
                            {
                                tracing::warn!(error = %report_error, "failed to report failure");
                            }
                            tokio::time::sleep(Duration::from_secs(cfg.poll_secs.max(1))).await;
                        }
                    }
                    drop(permit);
                });
            }
            Ok(None) => {
                drop(permit);
                tokio::time::sleep(Duration::from_secs(cfg.poll_secs)).await;
            }
            Err(error) => {
                drop(permit);
                tracing::error!(error = %error, "claim failed");
                tokio::time::sleep(Duration::from_secs(cfg.poll_secs.max(5))).await;
            }
        }
    }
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
