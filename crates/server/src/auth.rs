use axum::{
    extract::{Request, State},
    http::{header::AUTHORIZATION, HeaderMap, StatusCode},
    middleware::Next,
    response::Response,
};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use mongodb::bson::{doc, oid::ObjectId};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::state::SharedState;

#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    sub: String,
    exp: usize,
    iat: usize,
    jti: String,
}

pub fn issue_token(cfg: &Config, username: &str) -> anyhow::Result<String> {
    let now = chrono::Utc::now().timestamp() as usize;
    let claims = Claims {
        sub: username.to_string(),
        exp: now + 60 * 60 * 24 * 7,
        iat: now,
        jti: ObjectId::new().to_hex(),
    };
    Ok(encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(cfg.jwt_secret.as_bytes()),
    )?)
}

pub fn verify_token_exp(cfg: &Config, token: &str) -> Option<usize> {
    decode::<Claims>(
        token,
        &DecodingKey::from_secret(cfg.jwt_secret.as_bytes()),
        &Validation::default(),
    )
    .ok()
    .map(|data| data.claims.exp)
}

fn verify_token(cfg: &Config, token: &str) -> Option<String> {
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(cfg.jwt_secret.as_bytes()),
        &Validation::default(),
    )
    .ok()?;
    Some(data.claims.sub)
}

pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    format!("{digest:x}")
}

fn token_from_headers(headers: &HeaderMap) -> Option<String> {
    headers
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn token_from_query(req: &Request) -> Option<String> {
    let query = req.uri().query()?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == "token" && !value.is_empty()).then(|| value.to_string())
    })
}

pub fn token_from_request(req: &Request) -> Option<String> {
    token_from_headers(req.headers()).or_else(|| token_from_query(req))
}

pub async fn admin_auth(
    State(state): State<SharedState>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let token = token_from_request(&req).ok_or(StatusCode::UNAUTHORIZED)?;
    verify_token(&state.cfg, &token).ok_or(StatusCode::UNAUTHORIZED)?;

    let revoked = state
        .revoked_tokens
        .find_one(doc! { "token_hash": hash_token(&token) })
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "revocation lookup failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    if revoked.is_some() {
        return Err(StatusCode::UNAUTHORIZED);
    }

    Ok(next.run(req).await)
}

#[derive(Debug, Clone)]
pub struct MachineAuth {
    pub machine_id: ObjectId,
    pub machine_name: String,
    pub daily_day: Option<String>,
    pub daily_completed: i64,
    pub recent_content_ids: Vec<ObjectId>,
}

pub async fn agent_auth(
    State(state): State<SharedState>,
    mut req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let token = token_from_request(&req).ok_or(StatusCode::UNAUTHORIZED)?;
    let machine = state
        .machines
        .find_one(doc! { "access_token": &token })
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "agent auth db error");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::UNAUTHORIZED)?;

    if machine.status == "disabled" {
        return Err(StatusCode::FORBIDDEN);
    }
    if machine
        .token_expires_at
        .map(|expires| expires < mongodb::bson::DateTime::now())
        .unwrap_or(false)
    {
        return Err(StatusCode::UNAUTHORIZED);
    }

    req.extensions_mut().insert(MachineAuth {
        machine_id: machine.id,
        machine_name: machine.name,
        daily_day: machine.daily_day,
        daily_completed: machine.daily_completed,
        recent_content_ids: machine.recent_content_ids,
    });
    Ok(next.run(req).await)
}
