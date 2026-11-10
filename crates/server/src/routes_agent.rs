use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use mongodb::bson::{doc, oid::ObjectId};
use swarm_shared::{CompleteRequest, FailRequest};

use crate::auth::MachineAuth;
use crate::claim;
use crate::error::{bad, internal, not_found, ApiError};
use crate::routes_admin::serve_media;
use crate::state::SharedState;

fn parse_id(raw: &str) -> Result<ObjectId, ApiError> {
    ObjectId::parse_str(raw).map_err(|_| bad("invalid id"))
}

pub async fn claim_work(
    State(state): State<SharedState>,
    Extension(machine): Extension<MachineAuth>,
) -> Result<Response, ApiError> {
    match claim::claim(&state, &machine).await.map_err(internal)? {
        Some(payload) => Ok(Json(payload).into_response()),
        None => Ok(StatusCode::NO_CONTENT.into_response()),
    }
}

pub async fn heartbeat(
    State(state): State<SharedState>,
    Extension(machine): Extension<MachineAuth>,
) -> Result<StatusCode, ApiError> {
    let now = chrono::Utc::now();
    let now_ms = now.timestamp_millis();
    state
        .machines
        .update_one(
            doc! { "_id": machine.machine_id },
            doc! {
                "$set": {
                    "status": "online",
                    "last_seen_at": now.to_rfc3339()
                }
            },
        )
        .await
        .map_err(internal)?;
    state
        .assignments
        .update_many(
            doc! { "machine_id": machine.machine_id, "status": "in_progress" },
            doc! { "$set": { "lease_expires_at": now_ms + state.cfg.lease_secs * 1000 } },
        )
        .await
        .map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn complete(
    State(state): State<SharedState>,
    Extension(machine): Extension<MachineAuth>,
    Path(id): Path<String>,
    Json(body): Json<CompleteRequest>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let found = claim::complete(&state, machine.machine_id, id, body.result)
        .await
        .map_err(internal)?;
    if !found {
        return Err(not_found("assignment not found"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn fail(
    State(state): State<SharedState>,
    Extension(machine): Extension<MachineAuth>,
    Path(id): Path<String>,
    Json(body): Json<FailRequest>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let found = claim::fail(
        &state,
        machine.machine_id,
        id,
        body.error,
        body.retry.unwrap_or(true),
    )
    .await
    .map_err(internal)?;
    if !found {
        return Err(not_found("assignment not found"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn release(
    State(state): State<SharedState>,
    Extension(machine): Extension<MachineAuth>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let id = parse_id(&id)?;
    let found = claim::release(&state, machine.machine_id, id)
        .await
        .map_err(internal)?;
    if !found {
        return Err(not_found("assignment not found"));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn content_media(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    serve_media(&state, parse_id(&id)?).await
}
