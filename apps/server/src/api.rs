use crate::auth::{
    clear_session_cookie, cookie_value, hash_secret, normalize_pairing_code, optional_user,
    random_token, require_user, session_cookie, verify_password, SESSION_TTL_MS,
};
use crate::error::AppError;
use crate::state::AppState;
use crate::storage::{is_transcript_operation, now_ms};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use cli_manager_web_protocol::{
    AuthStatusResponse, BrowserEventPayload, DeviceView, HistorySessionSummary, OperationStatus,
    OperationView, ServerToDeviceFrame, WorkspaceSnapshot,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_OPERATION_PAYLOAD_BYTES: usize = 256 * 1024;
const ENABLED_OPERATION_KINDS: &[&str] = &[
    "conversation.start",
    "conversation.prompt",
    "conversation.history",
    "terminal.attach_image",
    "terminal.attach_file",
    "terminal.read_attachment",
    "terminal.transcript",
    "terminal.skills",
    "terminal.models",
    "project.tree.reorder",
    "project.start",
    "project.action",
    "ssh.hosts.list",
    "ssh.client_status",
    "ssh.test_connection",
    "ssh.check_path",
    "ssh.list_directories",
    "ssh.host.create",
    "ssh.host.update",
    "ssh.host.delete",
    "file.list",
    "file.search",
    "file.search_content",
    "file.read_text",
    "file.read_image",
    "file.create",
    "file.create_directory",
    "file.rename",
    "file.copy",
    "file.move",
    "file.delete",
    "git.status",
    "git.repositories",
    "git.history",
    "git.commit_detail",
    "git.commit_diff",
    "git.branches",
    "git.diff",
    "git.fetch",
    "git.checkout",
    "git.create_branch",
    "git.stage",
    "git.unstage",
    "git.commit",
    "git.pull",
    "git.push",
    "git.discard",
    "git.delete_untracked",
    "worktree.list",
    "worktree.create",
    "worktree.check_deps",
    "worktree.merge",
    "worktree.remove",
    "hook.status",
    "hook.install",
    "hook.repair",
    "hook.test",
    "hook.uninstall",
];

const CONFIRMED_OPERATION_KINDS: &[&str] = &[
    "ssh.host.create",
    "ssh.host.update",
    "ssh.host.delete",
    "file.create",
    "file.create_directory",
    "file.rename",
    "file.copy",
    "file.move",
    "file.delete",
    "git.fetch",
    "git.checkout",
    "git.create_branch",
    "git.stage",
    "git.unstage",
    "git.commit",
    "git.pull",
    "git.push",
    "git.discard",
    "git.delete_untracked",
    "worktree.create",
    "worktree.merge",
    "worktree.remove",
    "hook.install",
    "hook.repair",
    "hook.uninstall",
];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    status: &'static str,
    service: &'static str,
    version: &'static str,
}

pub async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: "cli-manager-web-server",
        version: env!("CARGO_PKG_VERSION"),
    })
}

pub async fn not_found() -> AppError {
    AppError::not_found("route_not_found", "API route not found")
}

pub async fn auth_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<AuthStatusResponse>, AppError> {
    let user = optional_user(&state, &headers).await?;
    let authenticated = user.is_some();
    Ok(Json(AuthStatusResponse {
        authenticated,
        device_scope: if authenticated {
            crate::auth::device_scope(&state, &headers).await?
        } else {
            None
        },
        trusted_network: authenticated && state.config.trusted_network,
        user,
    }))
}

#[derive(Deserialize)]
pub struct LoginRequest {
    username: String,
    password: String,
}

pub async fn login(
    State(state): State<AppState>,
    Json(request): Json<LoginRequest>,
) -> Result<Response, AppError> {
    if request.username.len() > 128 || request.password.len() > 1024 {
        return Err(AppError::bad_request(
            "invalid_credentials",
            "invalid username or password",
        ));
    }
    let Some(user) = state
        .storage
        .find_user_by_username(request.username.trim())
        .await?
    else {
        return Err(AppError::Api {
            status: StatusCode::UNAUTHORIZED,
            code: "invalid_credentials",
            message: "invalid username or password".to_string(),
        });
    };
    let password = request.password;
    let password_hash = user.password_hash.clone();
    let verified = tokio::task::spawn_blocking(move || verify_password(&password, &password_hash))
        .await
        .map_err(|err| AppError::Internal(format!("password verifier failed: {err}")))?;
    if !verified {
        return Err(AppError::Api {
            status: StatusCode::UNAUTHORIZED,
            code: "invalid_credentials",
            message: "invalid username or password".to_string(),
        });
    }
    let token = random_token();
    state
        .storage
        .create_browser_session(&hash_secret(&token), &user.id, now_ms() + SESSION_TTL_MS)
        .await?;
    let cookie = HeaderValue::from_str(&session_cookie(&token, state.config.cookie_secure))
        .map_err(|err| AppError::Internal(format!("invalid session cookie: {err}")))?;
    let mut response = Json(AuthStatusResponse {
        authenticated: true,
        device_scope: None,
        trusted_network: state.config.trusted_network,
        user: Some(cli_manager_web_protocol::UserView {
            id: user.id,
            username: user.username,
        }),
    })
    .into_response();
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    Ok(response)
}

#[derive(Serialize)]
pub struct OkResponse {
    ok: bool,
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if let Some(token) = cookie_value(&headers) {
        state
            .storage
            .delete_browser_session(&hash_secret(&token))
            .await?;
    }
    let cookie = HeaderValue::from_str(&clear_session_cookie(state.config.cookie_secure))
        .map_err(|err| AppError::Internal(format!("invalid clear cookie: {err}")))?;
    let mut response = Json(OkResponse { ok: true }).into_response();
    response.headers_mut().insert(header::SET_COOKIE, cookie);
    Ok(response)
}

#[derive(Serialize)]
pub struct DevicesResponse {
    devices: Vec<DeviceView>,
}

pub async fn list_devices(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<DevicesResponse>, AppError> {
    let user = require_user(&state, &headers).await?;
    Ok(Json(DevicesResponse {
        devices: {
            let scope = crate::auth::device_scope(&state, &headers).await?;
            state
                .storage
                .list_devices(&user.id)
                .await?
                .into_iter()
                .filter(|device| scope.as_ref().is_none_or(|id| id == &device.id))
                .collect()
        },
    }))
}

pub async fn remove_device(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Json<OkResponse>, AppError> {
    let user = crate::auth::require_full_user(&state, &headers).await?;
    if !state
        .storage
        .remove_device_for_user(&user.id, &device_id)
        .await?
    {
        return Err(AppError::not_found("device_not_found", "device not found"));
    }
    Ok(Json(OkResponse { ok: true }))
}

pub async fn get_device_wallpaper(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(device_id): Path<String>,
) -> Result<Response, AppError> {
    let user = require_user(&state, &headers).await?;
    crate::auth::require_device_scope(&state, &headers, &device_id).await?;
    let wallpaper = state
        .storage
        .device_wallpaper_for_user(&user.id, &device_id)
        .await?
        .ok_or_else(|| AppError::not_found("wallpaper_not_found", "device wallpaper not found"))?;
    let mut response = wallpaper.bytes.into_response();
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    response.headers_mut().insert(
        header::ETAG,
        HeaderValue::from_str(&format!("\"{}\"", wallpaper.revision))
            .map_err(|error| AppError::Internal(format!("invalid wallpaper revision: {error}")))?,
    );
    Ok(response)
}

#[derive(Deserialize)]
pub struct PairingClaimRequest {
    code: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    id: String,
    status: &'static str,
    expires_at: i64,
}

#[derive(Serialize)]
pub struct PairingClaimResponse {
    pairing: PairingView,
    device: DeviceView,
}

pub async fn claim_pairing(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<PairingClaimRequest>,
) -> Result<Json<PairingClaimResponse>, AppError> {
    let user = crate::auth::require_full_user(&state, &headers).await?;
    let code = normalize_pairing_code(&request.code)?;
    let device_token = random_token();
    let claim = state
        .storage
        .claim_pairing(&hash_secret(&code), &user.id, &hash_secret(&device_token))
        .await?;
    if !state
        .registry
        .send_device(
            &claim.device.id,
            ServerToDeviceFrame::PairingClaimed {
                pairing_id: claim.pairing_id.clone(),
                device_token,
            },
        )
        .await
    {
        state
            .storage
            .rollback_pairing_claim(&claim.pairing_id, &user.id)
            .await?;
        return Err(AppError::conflict(
            "device_disconnected",
            "device disconnected before pairing completed",
        ));
    }
    if let Err(error) = state
        .publish_event(
            &user.id,
            BrowserEventPayload::PairingUpdated {
                pairing_id: claim.pairing_id.clone(),
                status: "claimed".to_string(),
                device_id: claim.device.id.clone(),
            },
        )
        .await
    {
        tracing::warn!(%error, pairing_id = %claim.pairing_id, "pairing event publish failed");
    }
    if let Err(error) = state
        .publish_event(
            &user.id,
            BrowserEventPayload::DeviceUpdated {
                device: claim.device.clone(),
            },
        )
        .await
    {
        tracing::warn!(%error, device_id = %claim.device.id, "paired device event publish failed");
    }
    Ok(Json(PairingClaimResponse {
        pairing: PairingView {
            id: claim.pairing_id,
            status: "claimed",
            expires_at: claim.expires_at,
        },
        device: claim.device,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryQuery {
    device_id: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryResponse {
    items: Vec<HistorySessionSummary>,
    next_offset: Option<u32>,
    workspace: Option<WorkspaceSnapshot>,
}

pub async fn list_history(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(mut query): Query<HistoryQuery>,
) -> Result<Json<HistoryResponse>, AppError> {
    let user = require_user(&state, &headers).await?;
    if let Some(scope) = crate::auth::device_scope(&state, &headers).await? {
        if query.device_id.as_ref().is_some_and(|id| id != &scope) {
            return Err(AppError::forbidden(
                "device_scope_forbidden",
                "device is outside this browser authorization",
            ));
        }
        query.device_id = Some(scope);
    }
    if let Some(device_id) = query.device_id.as_deref() {
        state
            .storage
            .device_for_user(&user.id, device_id)
            .await?
            .ok_or_else(|| AppError::not_found("device_not_found", "device not found"))?;
    }
    let limit = query.limit.unwrap_or(50).clamp(1, 100);
    let offset = query.offset.unwrap_or(0);
    let items = state
        .storage
        .list_history(&user.id, query.device_id.as_deref(), limit, offset)
        .await?;
    let next_offset = (items.len() == limit as usize).then_some(offset + limit);
    let workspace = match query.device_id.as_deref() {
        Some(device_id) => state.storage.workspace_snapshot(device_id).await?,
        None => None,
    };
    Ok(Json(HistoryResponse {
        items,
        next_offset,
        workspace,
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateOperationRequest {
    device_id: String,
    kind: String,
    idempotency_key: String,
    payload: Value,
}

#[derive(Serialize)]
pub struct OperationResponse {
    operation: OperationView,
}

pub async fn create_operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(request): Json<CreateOperationRequest>,
) -> Result<(StatusCode, Json<OperationResponse>), AppError> {
    let user = require_user(&state, &headers).await?;
    validate_operation_request(&request)?;
    crate::auth::require_device_scope(&state, &headers, &request.device_id).await?;
    let device = state
        .storage
        .device_for_user(&user.id, &request.device_id)
        .await?
        .ok_or_else(|| AppError::not_found("device_not_found", "device not found"))?;
    if let Some(operation) = state
        .storage
        .operation_by_idempotency(&user.id, &request.idempotency_key)
        .await?
    {
        if !operation_matches_request(&operation, &request) {
            return Err(AppError::conflict(
                "idempotency_conflict",
                "idempotencyKey was already used for a different operation",
            ));
        }
        return Ok((StatusCode::OK, Json(OperationResponse { operation })));
    }
    let required_capability = operation_capability(&request.kind);
    if !device
        .capabilities
        .iter()
        .any(|capability| capability == required_capability)
    {
        return Err(AppError::conflict(
            "device_capability_unavailable",
            "the selected device does not support this operation",
        ));
    }
    if !state.registry.is_device_online(&request.device_id).await {
        return Err(AppError::conflict("device_offline", "device is offline"));
    }
    // Retention is bounded background work, never a prerequisite for a read.
    if is_transcript_operation(&request.kind) {
        state.storage.schedule_transcript_prune(now_ms());
    }
    let mut operation = state
        .storage
        .create_operation(
            &user.id,
            &request.device_id,
            &request.kind,
            &request.idempotency_key,
            &request.payload,
            OperationStatus::Submitted,
        )
        .await?;
    if !operation_matches_request(&operation, &request) {
        return Err(AppError::conflict(
            "idempotency_conflict",
            "idempotencyKey was already used for a different operation",
        ));
    }
    if !state
        .registry
        .send_device(
            &request.device_id,
            ServerToDeviceFrame::OperationRequest {
                operation: operation.clone(),
            },
        )
        .await
    {
        if let Some((_, updated)) = state
            .storage
            .update_operation_status(
                &request.device_id,
                &operation.id,
                OperationStatus::WaitingDevice,
                None,
                None,
            )
            .await?
        {
            operation = updated;
        }
    }
    if let Err(error) = state
        .publish_event(
            &user.id,
            BrowserEventPayload::OperationUpdated {
                operation: operation.clone(),
            },
        )
        .await
    {
        tracing::warn!(%error, operation_id = %operation.id, "operation event publish failed");
    }
    Ok((StatusCode::CREATED, Json(OperationResponse { operation })))
}

pub async fn get_operation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<OperationResponse>, AppError> {
    let user = require_user(&state, &headers).await?;
    let operation = state
        .storage
        .operation_for_user(&user.id, &operation_id)
        .await?
        .ok_or_else(|| AppError::not_found("operation_not_found", "operation not found"))?;
    crate::auth::require_device_scope(&state, &headers, &operation.device_id).await?;
    Ok(Json(OperationResponse { operation }))
}

fn validate_operation_request(request: &CreateOperationRequest) -> Result<(), AppError> {
    if request.device_id.is_empty() || request.device_id.len() > 128 {
        return Err(AppError::bad_request(
            "invalid_device_id",
            "invalid deviceId",
        ));
    }
    if request.kind.is_empty() || request.kind.len() > 128 {
        return Err(AppError::bad_request(
            "invalid_operation_kind",
            "invalid operation kind",
        ));
    }
    if !ENABLED_OPERATION_KINDS.contains(&request.kind.as_str()) {
        return Err(AppError::bad_request(
            "unsupported_operation_kind",
            "operation kind is not enabled for this Web release",
        ));
    }
    if request.idempotency_key.is_empty() || request.idempotency_key.len() > 128 {
        return Err(AppError::bad_request(
            "invalid_idempotency_key",
            "invalid idempotencyKey",
        ));
    }
    let Some(payload) = request.payload.as_object() else {
        return Err(AppError::bad_request(
            "invalid_operation_payload",
            "operation payload must be an object",
        ));
    };
    if serde_json::to_vec(&request.payload)?.len() > MAX_OPERATION_PAYLOAD_BYTES {
        return Err(AppError::bad_request(
            "operation_payload_too_large",
            "operation payload is too large",
        ));
    }
    if matches!(
        request.kind.as_str(),
        "terminal.transcript" | "terminal.skills" | "terminal.models"
    ) {
        for key in ["projectId", "sessionId"] {
            if payload
                .get(key)
                .and_then(Value::as_str)
                .is_none_or(|value| {
                    value.trim().is_empty()
                        || value.len() > 128
                        || value.chars().any(char::is_control)
                })
            {
                return Err(AppError::bad_request(
                    "invalid_operation_payload",
                    "terminal reads require registered context IDs",
                ));
            }
        }
        if request.kind == "terminal.transcript" && payload
            .get("before")
            .is_some_and(|value| value.as_u64().is_none_or(|cursor| cursor > 10_000_000))
        {
            return Err(AppError::bad_request(
                "invalid_operation_payload",
                "invalid transcript cursor",
            ));
        }
    }
    if request.kind == "terminal.attach_image" {
        let data = payload.get("dataBase64").and_then(Value::as_str).filter(|value| !value.is_empty()).ok_or_else(|| AppError::bad_request("invalid_operation_payload", "dataBase64 is required"))?;
        if data.len() > 240_000 || payload.get("sessionId").and_then(Value::as_str).is_none_or(|value| value.is_empty()) {
            return Err(AppError::bad_request("invalid_operation_payload", "invalid image upload payload"));
        }
    }
    if request.kind == "terminal.attach_file" {
        let valid_session = payload
            .get("sessionId")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                !value.trim().is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
            });
        let valid_upload = payload
            .get("uploadId")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                !value.is_empty()
                    && value.len() <= 64
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
            });
        let valid_name = payload
            .get("fileName")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                let trimmed = value.trim();
                !trimmed.is_empty()
                    && trimmed != "."
                    && trimmed != ".."
                    && trimmed.len() <= 255
                    && !trimmed.contains('/')
                    && !trimmed.contains('\\')
                    && !trimmed.chars().any(char::is_control)
            });
        if !valid_session || !valid_upload || !valid_name {
            return Err(AppError::bad_request(
                "invalid_operation_payload",
                "invalid staged file attachment payload",
            ));
        }
    }
    if request.kind == "terminal.read_attachment" {
        let valid = payload
            .get("fileName")
            .and_then(Value::as_str)
            .is_some_and(|value| {
                let trimmed = value.trim();
                !trimmed.is_empty()
                    && trimmed == value
                    && trimmed != "."
                    && !value.ends_with('.')
                    && value.len() <= 255
                    && !value.contains('/')
                    && !value.contains('\\')
                    && !value.contains("..")
                    && !value.chars().any(char::is_control)
            });
        if !valid {
            return Err(AppError::bad_request(
                "invalid_operation_payload",
                "invalid attachment fileName",
            ));
        }
    }

    if matches!(
        request.kind.as_str(),
        "conversation.start" | "conversation.prompt"
    ) && payload
        .get("prompt")
        .and_then(Value::as_str)
        .is_none_or(|prompt| prompt.trim().is_empty())
    {
        return Err(AppError::bad_request(
            "invalid_operation_payload",
            "payload.prompt must be a non-empty string",
        ));
    }
    for forbidden in [
        "cwd",
        "rootPath",
        "projectPath",
        "projectKey",
        "envVars",
        "startupCmd",
        "identityFile",
        "proxyCommand",
        "credentialRef",
    ] {
        if payload.contains_key(forbidden) {
            return Err(AppError::bad_request(
                "local_context_forbidden",
                "operation payload must use registered project and Worktree IDs",
            ));
        }
    }
    if request.kind == "terminal.attach_image" {
        let data = payload.get("dataBase64").and_then(Value::as_str).filter(|value| !value.is_empty()).ok_or_else(|| AppError::bad_request("invalid_operation_payload", "dataBase64 is required"))?;
        if data.len() > 240_000 || payload.get("sessionId").and_then(Value::as_str).is_none_or(|value| value.is_empty()) {
            return Err(AppError::bad_request("invalid_operation_payload", "invalid image upload payload"));
        }
    }

    if matches!(
        request.kind.as_str(),
        "conversation.start" | "conversation.prompt" | "conversation.history"
    ) {
        if payload
            .get("source")
            .and_then(Value::as_str)
            .is_none_or(|source| !matches!(source, "claude" | "codex"))
            || payload
                .get("projectId")
                .and_then(Value::as_str)
                .is_none_or(|project_id| project_id.trim().is_empty())
        {
            return Err(AppError::bad_request(
                "invalid_operation_payload",
                "conversation operations require source and projectId",
            ));
        }
        if matches!(
            request.kind.as_str(),
            "conversation.prompt" | "conversation.history"
        ) && payload
            .get("sessionId")
            .and_then(Value::as_str)
            .is_none_or(|session_id| session_id.trim().is_empty())
        {
            return Err(AppError::bad_request(
                "invalid_operation_payload",
                "this conversation operation requires sessionId",
            ));
        }
    }
    if (operation_requires_confirmation(&request.kind)
        || project_action_requires_confirmation(&request.kind, payload))
        && payload.get("confirmed").and_then(Value::as_bool) != Some(true)
    {
        return Err(AppError::bad_request(
            "operation_confirmation_required",
            "this operation requires explicit confirmation",
        ));
    }
    if request.kind == "ssh.test_connection"
        && payload.get("acceptNewHostKey").and_then(Value::as_bool) == Some(true)
        && payload.get("confirmed").and_then(Value::as_bool) != Some(true)
    {
        return Err(AppError::bad_request(
            "operation_confirmation_required",
            "accepting a new SSH host key requires explicit confirmation",
        ));
    }
    Ok(())
}

fn operation_capability(kind: &str) -> &'static str {
    if kind == "terminal.skills" {
        return "terminal.skills";
    }
    if kind == "terminal.models" {
        return "terminal.models";
    }
    if kind == "terminal.transcript" {
        return "terminal.transcript";
    }
    if kind == "terminal.read_attachment" {
        return "terminal.read_attachment";
    }
    if kind == "terminal.attach_file" {
        return "terminal.attach_file";
    }
    match kind.split_once('.').map(|(prefix, _)| prefix) {
        Some("conversation") => "conversation",
        Some("terminal") => "conversation",
        Some("project") => "project.management",
        Some("ssh") => "ssh.management",
        Some("file") => "file.management",
        Some("git") => "git.management",
        Some("worktree") => "worktree.management",
        Some("hook") => "hook.management",
        _ => "unsupported",
    }
}

fn operation_requires_confirmation(kind: &str) -> bool {
    CONFIRMED_OPERATION_KINDS.contains(&kind)
}

fn project_action_requires_confirmation(
    kind: &str,
    payload: &serde_json::Map<String, Value>,
) -> bool {
    if kind != "project.action" {
        return false;
    }
    matches!(
        payload.get("action").and_then(Value::as_str),
        Some(
            "project.delete"
                | "group.delete"
                | "worktree.discard"
                | "worktree.finish"
                | "group.stop"
        )
    )
}

fn operation_matches_request(operation: &OperationView, request: &CreateOperationRequest) -> bool {
    operation.device_id == request.device_id
        && operation.kind == request.kind
        && operation.payload == request.payload
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(kind: &str, payload: Value) -> CreateOperationRequest {
        CreateOperationRequest {
            device_id: "device-1".to_string(),
            kind: kind.to_string(),
            idempotency_key: "request-1".to_string(),
            payload,
        }
    }

    #[test]
    fn operation_validation_rejects_unsupported_kinds() {
        let error = validate_operation_request(&request(
            "shell.execute",
            serde_json::json!({ "prompt": "hello" }),
        ));
        assert!(error.is_err());
    }

    #[test]
    fn terminal_transcript_requires_registered_ids_and_a_bounded_cursor() {
        assert_eq!(
            operation_capability("terminal.transcript"),
            "terminal.transcript"
        );
        assert!(validate_operation_request(&request(
            "terminal.transcript",
            serde_json::json!({"projectId":"p1","sessionId":"pty-a","before":40})
        ))
        .is_ok());
        for payload in [
            serde_json::json!({"sessionId":"pty-a"}),
            serde_json::json!({"projectId":"p1","sessionId":""}),
            serde_json::json!({"projectId":"p1","sessionId":"pty-a","before":-1}),
            serde_json::json!({"projectId":"p1","sessionId":"pty-a","before":1.5}),
            serde_json::json!({"projectId":"p1","sessionId":"pty-a","cwd":"/private"}),
        ] {
            assert!(validate_operation_request(&request("terminal.transcript", payload)).is_err());
        }
    }

    #[test]
    fn terminal_skills_requires_its_capability_and_registered_context() {
        assert_eq!(operation_capability("terminal.skills"), "terminal.skills");
        assert!(!operation_requires_confirmation("terminal.skills"));
        assert!(validate_operation_request(&request("terminal.skills", serde_json::json!({
            "projectId": "p1", "worktreeId": "wt", "sessionId": "pty-a"
        }))).is_ok());
        for payload in [
            serde_json::json!({"sessionId":"pty-a"}),
            serde_json::json!({"projectId":"p1","sessionId":""}),
            serde_json::json!({"projectId":"p1","sessionId":"pty\na"}),
            serde_json::json!({"projectId":"p1","sessionId":"pty-a","cwd":"/private"}),
        ] {
            assert!(validate_operation_request(&request("terminal.skills", payload)).is_err());
        }
    }

    #[test]
    fn operation_validation_requires_prompt_text() {
        let error = validate_operation_request(&request(
            "conversation.start",
            serde_json::json!({ "prompt": "  " }),
        ));
        assert!(error.is_err());
    }

    #[test]
    fn conversation_operation_requires_registered_context_ids() {
        assert!(validate_operation_request(&request(
            "conversation.history",
            serde_json::json!({"source":"codex","projectId":"project-1","sessionId":"session"})
        ))
        .is_ok());
        assert!(validate_operation_request(&request(
            "conversation.history",
            serde_json::json!({"source":"codex","projectId":"project-1"})
        ))
        .is_err());
        assert!(validate_operation_request(&request(
            "conversation.start",
            serde_json::json!({ "prompt": "hello", "source": "codex" }),
        ))
        .is_err());
        assert!(validate_operation_request(&request(
            "conversation.start",
            serde_json::json!({ "prompt": "hello", "source": "codex", "projectId": "project-1" }),
        ))
        .is_ok());
        assert!(validate_operation_request(&request(
            "conversation.start",
            serde_json::json!({ "prompt": "hello", "source": "codex", "projectId": "project-1", "cwd": "C:/repo" }),
        ))
        .is_err());
    }

    #[test]
    fn management_operation_requires_explicit_confirmation() {
        assert!(validate_operation_request(&request(
            "file.delete",
            serde_json::json!({ "projectId": "p", "path": "a.txt" }),
        ))
        .is_err());
        assert!(validate_operation_request(&request(
            "file.delete",
            serde_json::json!({ "projectId": "p", "path": "a.txt", "confirmed": true }),
        ))
        .is_ok());
    }

    #[test]
    fn management_read_operation_does_not_require_confirmation() {
        assert!(validate_operation_request(&request(
            "git.status",
            serde_json::json!({ "projectId": "p" }),
        ))
        .is_ok());
        assert_eq!(operation_capability("hook.status"), "hook.management");
        assert!(validate_operation_request(&request(
            "project.tree.reorder",
            serde_json::json!({
                "itemType": "project",
                "itemId": "project-1",
                "targetParentId": null,
                "orderedIds": ["project-1"]
            }),
        ))
        .is_ok());
        assert_eq!(
            operation_capability("project.tree.reorder"),
            "project.management"
        );
        assert!(validate_operation_request(&request(
            "project.start",
            serde_json::json!({
                "targetType": "project",
                "targetId": "project-1",
                "launchMode": "internal"
            }),
        ))
        .is_ok());
        assert_eq!(operation_capability("project.start"), "project.management");
    }

    #[test]
    fn p1_file_and_diff_operations_are_enabled_without_confirmation() {
        assert!(validate_operation_request(&request(
            "file.read_text",
            serde_json::json!({ "projectId": "project-1", "path": "src/main.rs" }),
        ))
        .is_ok());
        assert!(validate_operation_request(&request(
            "file.read_image",
            serde_json::json!({ "projectId": "project-1", "path": "docs/logo.png" }),
        ))
        .is_ok());
        assert!(validate_operation_request(&request(
            "git.diff",
            serde_json::json!({ "projectId": "project-1", "path": "src/main.rs", "status": "M" }),
        ))
        .is_ok());
        assert_eq!(operation_capability("git.diff"), "git.management");
    }

    #[test]
    fn project_action_destructive_operation_requires_confirmation() {
        assert!(validate_operation_request(&request(
            "project.action",
            serde_json::json!({
                "action": "project.delete",
                "targetType": "project",
                "targetId": "project-1"
            }),
        ))
        .is_err());
        assert!(validate_operation_request(&request(
            "project.action",
            serde_json::json!({
                "action": "project.delete",
                "targetType": "project",
                "targetId": "project-1",
                "confirmed": true
            }),
        ))
        .is_ok());
    }

    #[test]
    fn git_fetch_requires_explicit_confirmation() {
        assert!(validate_operation_request(&request(
            "git.fetch",
            serde_json::json!({ "projectId": "p" }),
        ))
        .is_err());
        assert!(validate_operation_request(&request(
            "git.fetch",
            serde_json::json!({ "projectId": "p", "confirmed": true }),
        ))
        .is_ok());
    }

    #[test]
    fn git_history_reads_are_enabled_without_weakening_write_confirmation() {
        for kind in ["git.repositories", "git.history", "git.commit_detail", "git.commit_diff"] {
            assert!(validate_operation_request(&request(
                kind,
                serde_json::json!({ "projectId": "p", "repository": "nested" }),
            )).is_ok());
            assert_eq!(operation_capability(kind), "git.management");
            assert!(!operation_requires_confirmation(kind));
        }
        for kind in ["git.fetch", "git.commit", "git.push", "git.discard"] {
            assert!(operation_requires_confirmation(kind));
            assert!(validate_operation_request(&request(kind, serde_json::json!({ "projectId": "p" }))).is_err());
        }
    }

    #[test]
    fn terminal_read_attachment_validates_single_segment_filename_and_capability() {
        assert_eq!(
            operation_capability("terminal.read_attachment"),
            "terminal.read_attachment"
        );
        assert!(!operation_requires_confirmation("terminal.read_attachment"));
        assert!(validate_operation_request(&request(
            "terminal.read_attachment",
            serde_json::json!({ "fileName": "clipboard-image.png" }),
        ))
        .is_ok());

        for payload in [
            serde_json::json!({}),
            serde_json::json!({ "fileName": "" }),
            serde_json::json!({ "fileName": "   " }),
            serde_json::json!({ "fileName": "." }),
            serde_json::json!({ "fileName": ".." }),
            serde_json::json!({ "fileName": "../secret.png" }),
            serde_json::json!({ "fileName": "a/b.png" }),
            serde_json::json!({ "fileName": "a\\b.png" }),
            serde_json::json!({ "fileName": "bad\n.png" }),
            serde_json::json!({ "fileName": "bad\0.png" }),
            serde_json::json!({ "fileName": format!("{}.png", "a".repeat(252)) }),
            serde_json::json!({ "fileName": "clipboard.png", "cwd": "/private" }),
        ] {
            assert!(
                validate_operation_request(&request("terminal.read_attachment", payload)).is_err()
            );
        }
    }

    #[test]
    fn terminal_attach_file_and_models_validate_payload_and_capability() {
        assert_eq!(operation_capability("terminal.attach_file"), "terminal.attach_file");
        assert!(!operation_requires_confirmation("terminal.attach_file"));
        assert!(validate_operation_request(&request(
            "terminal.attach_file",
            serde_json::json!({
                "sessionId": "pty-1",
                "uploadId": "550e8400-e29b-41d4-a716-446655440000",
                "fileName": "report.pdf"
            }),
        ))
        .is_ok());
        for payload in [
            serde_json::json!({"sessionId":"pty-1","uploadId":"../bad","fileName":"report.pdf"}),
            serde_json::json!({"sessionId":"pty-1","uploadId":"id-1","fileName":"a/b.pdf"}),
            serde_json::json!({"sessionId":"pty-1","uploadId":"id-1","fileName":"a\\b.pdf"}),
            serde_json::json!({"sessionId":"","uploadId":"id-1","fileName":"report.pdf"}),
            serde_json::json!({"sessionId":"pty-1","uploadId":"id-1","fileName":"report.pdf","cwd":"/tmp"}),
        ] {
            assert!(validate_operation_request(&request("terminal.attach_file", payload)).is_err());
        }

        assert_eq!(operation_capability("terminal.models"), "terminal.models");
        assert!(!operation_requires_confirmation("terminal.models"));
        assert!(validate_operation_request(&request(
            "terminal.models",
            serde_json::json!({"projectId":"p1","sessionId":"pty-1"}),
        ))
        .is_ok());
        for payload in [
            serde_json::json!({"sessionId":"pty-1"}),
            serde_json::json!({"projectId":"p1","sessionId":""}),
            serde_json::json!({"projectId":"p1","sessionId":"pty-1","cwd":"/private"}),
        ] {
            assert!(validate_operation_request(&request("terminal.models", payload)).is_err());
        }
    }
}
