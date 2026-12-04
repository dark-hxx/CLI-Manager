use crate::{auth, error::AppError, state::AppState};
use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path as StdPath, PathBuf},
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 100 * 1024 * 1024;
const MAX_STAGED_FILES: usize = 32;
const STAGED_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone)]
struct StagedAttachment {
    user_id: String,
    device_id: String,
    path: PathBuf,
    size_bytes: usize,
    created_at: Instant,
}

pub struct AttachmentStore {
    root_dir: PathBuf,
    entries: Mutex<HashMap<String, StagedAttachment>>,
}

impl Default for AttachmentStore {
    fn default() -> Self {
        Self::with_root_dir(std::env::temp_dir().join("cli-manager-web-uploads"))
    }
}

impl AttachmentStore {
    pub fn with_root_dir(root_dir: PathBuf) -> Self {
        Self {
            root_dir,
            entries: Mutex::new(HashMap::new()),
        }
    }

    async fn prune_expired(&self) {
        let mut stale_paths = Vec::new();
        {
            let Ok(mut entries) = self.entries.lock() else {
                return;
            };
            let now = Instant::now();
            entries.retain(|_, entry| {
                let expired = now.duration_since(entry.created_at) >= STAGED_TTL;
                if expired {
                    stale_paths.push(entry.path.clone());
                }
                !expired
            });
        }
        for path in stale_paths {
            let _ = tokio::fs::remove_file(path).await;
        }
        sweep_orphaned_temp_files(&self.root_dir).await;
    }

    fn has_capacity(&self, incoming_bytes: usize) -> Result<(), AppError> {
        let entries = self
            .entries
            .lock()
            .map_err(|_| AppError::Internal("attachment store lock poisoned".into()))?;
        if entries.len() >= MAX_STAGED_FILES {
            return Err(AppError::conflict(
                "attachment_staging_full",
                "too many staged attachments pending delivery",
            ));
        }
        let total: usize = entries.values().map(|entry| entry.size_bytes).sum();
        if total.saturating_add(incoming_bytes) > MAX_TOTAL_BYTES {
            return Err(AppError::conflict(
                "attachment_staging_full",
                "attachment staging quota exceeded",
            ));
        }
        Ok(())
    }

    fn insert(&self, upload_id: String, entry: StagedAttachment) -> Result<(), AppError> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| AppError::Internal("attachment store lock poisoned".into()))?;
        let now = Instant::now();
        let expired: Vec<String> = entries
            .iter()
            .filter(|(_, item)| now.duration_since(item.created_at) >= STAGED_TTL)
            .map(|(key, _)| key.clone())
            .collect();
        for key in expired {
            if let Some(removed) = entries.remove(&key) {
                let _ = std::fs::remove_file(removed.path);
            }
        }
        if entries.len() >= MAX_STAGED_FILES {
            return Err(AppError::conflict(
                "attachment_staging_full",
                "too many staged attachments pending delivery",
            ));
        }
        let total: usize = entries.values().map(|item| item.size_bytes).sum();
        if total.saturating_add(entry.size_bytes) > MAX_TOTAL_BYTES {
            return Err(AppError::conflict(
                "attachment_staging_full",
                "attachment staging quota exceeded",
            ));
        }
        entries.insert(upload_id, entry);
        Ok(())
    }

    fn take_for_device(
        &self,
        upload_id: &str,
        user_id: &str,
        device_id: &str,
    ) -> Result<Option<StagedAttachment>, AppError> {
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| AppError::Internal("attachment store lock poisoned".into()))?;
        let Some(existing) = entries.get(upload_id) else {
            return Ok(None);
        };
        if existing.created_at.elapsed() >= STAGED_TTL {
            let expired = entries.remove(upload_id).expect("checked present");
            let _ = std::fs::remove_file(expired.path);
            return Ok(None);
        }
        if existing.user_id != user_id || existing.device_id != device_id {
            return Ok(None);
        }
        Ok(entries.remove(upload_id))
    }
}

impl Drop for AttachmentStore {
    fn drop(&mut self) {
        if let Ok(mut entries) = self.entries.lock() {
            for (_, entry) in entries.drain() {
                let _ = std::fs::remove_file(entry.path);
            }
        }
    }
}

struct TempPathGuard {
    path: Option<PathBuf>,
}

impl TempPathGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for TempPathGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

async fn sweep_orphaned_temp_files(root_dir: &StdPath) {
    let Ok(mut dir) = tokio::fs::read_dir(root_dir).await else {
        return;
    };
    let now = SystemTime::now();
    while let Ok(Some(entry)) = dir.next_entry().await {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("bin") {
            continue;
        }
        let Ok(meta) = tokio::fs::symlink_metadata(&path).await else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if now.duration_since(modified).unwrap_or_default() >= STAGED_TTL {
            let _ = tokio::fs::remove_file(&path).await;
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadQuery {
    device_id: String,
    file_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadQuery {
    device_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadResponse {
    upload_id: String,
    file_name: String,
    size_bytes: usize,
}

fn validate_upload_file_name(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.len() > 255
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.chars().any(char::is_control)
    {
        return Err(AppError::bad_request(
            "invalid_file_name",
            "invalid attachment fileName",
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_upload_id(upload_id: &str) -> Result<(), AppError> {
    if upload_id.is_empty()
        || upload_id.len() > 64
        || !upload_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(AppError::bad_request(
            "invalid_upload_id",
            "invalid uploadId",
        ));
    }
    Ok(())
}

async fn verify_device_bearer(
    state: &AppState,
    headers: &HeaderMap,
    device_id: &str,
) -> Result<String, AppError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| value.len() <= 128)
        .ok_or_else(AppError::unauthorized)?;
    if !state
        .storage
        .verify_device_token(device_id, &auth::hash_secret(token))
        .await?
    {
        return Err(AppError::unauthorized());
    }
    state
        .storage
        .device_user_id(device_id)
        .await?
        .ok_or_else(AppError::unauthorized)
}

pub async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> Result<Json<UploadResponse>, AppError> {
    let user = auth::require_user(&state, &headers).await?;
    if query.device_id.is_empty() || query.device_id.len() > 128 {
        return Err(AppError::bad_request(
            "invalid_device_id",
            "invalid deviceId",
        ));
    }
    auth::require_device_scope(&state, &headers, &query.device_id).await?;
    let file_name = validate_upload_file_name(&query.file_name)?;
    state
        .storage
        .device_for_user(&user.id, &query.device_id)
        .await?
        .ok_or_else(|| AppError::not_found("device_not_found", "device not found"))?;
    if !state.registry.is_device_online(&query.device_id).await {
        return Err(AppError::conflict("device_offline", "device is offline"));
    }

    state.attachments.prune_expired().await;
    if let Some(content_length) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
    {
        if content_length > MAX_ATTACHMENT_BYTES as u64 {
            return Err(AppError::Api {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                code: "attachment_too_large",
                message: "attachment exceeds 20 MiB limit".into(),
            });
        }
        state.attachments.has_capacity(content_length as usize)?;
    } else {
        state.attachments.has_capacity(0)?;
    }

    tokio::fs::create_dir_all(&state.attachments.root_dir)
        .await
        .map_err(|err| AppError::Internal(format!("create staging dir failed: {err}")))?;
    let upload_id = Uuid::new_v4().to_string();
    let temp_path = state.attachments.root_dir.join(format!("{upload_id}.bin"));
    let mut guard = TempPathGuard::new(temp_path.clone());
    let mut file = tokio::fs::File::create(&temp_path)
        .await
        .map_err(|err| AppError::Internal(format!("create staging file failed: {err}")))?;

    let mut stream = body.into_data_stream();
    let mut size_bytes: usize = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| {
            if err.to_string().contains("length limit") {
                AppError::Api {
                    status: StatusCode::PAYLOAD_TOO_LARGE,
                    code: "attachment_too_large",
                    message: "attachment exceeds 20 MiB limit".into(),
                }
            } else {
                AppError::bad_request("invalid_upload_body", format!("upload read failed: {err}"))
            }
        })?;
        size_bytes = size_bytes.saturating_add(chunk.len());
        if size_bytes > MAX_ATTACHMENT_BYTES {
            return Err(AppError::Api {
                status: StatusCode::PAYLOAD_TOO_LARGE,
                code: "attachment_too_large",
                message: "attachment exceeds 20 MiB limit".into(),
            });
        }
        file.write_all(&chunk)
            .await
            .map_err(|err| AppError::Internal(format!("write staging file failed: {err}")))?;
    }
    file.flush()
        .await
        .map_err(|err| AppError::Internal(format!("flush staging file failed: {err}")))?;
    drop(file);

    state.attachments.insert(
        upload_id.clone(),
        StagedAttachment {
            user_id: user.id,
            device_id: query.device_id,
            path: temp_path,
            size_bytes,
            created_at: Instant::now(),
        },
    )?;
    guard.disarm();

    Ok(Json(UploadResponse {
        upload_id,
        file_name,
        size_bytes,
    }))
}

pub async fn download(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(upload_id): Path<String>,
    Query(query): Query<DownloadQuery>,
) -> Result<Response, AppError> {
    validate_upload_id(&upload_id)?;
    if query.device_id.is_empty() || query.device_id.len() > 128 {
        return Err(AppError::bad_request(
            "invalid_device_id",
            "invalid deviceId",
        ));
    }
    let owner_user_id = verify_device_bearer(&state, &headers, &query.device_id).await?;
    state.attachments.prune_expired().await;

    let entry = state
        .attachments
        .take_for_device(&upload_id, &owner_user_id, &query.device_id)?
        .ok_or_else(|| {
            AppError::not_found("attachment_not_found", "staged attachment not found")
        })?;

    let mut guard = TempPathGuard::new(entry.path.clone());
    let bytes = tokio::fs::read(&entry.path).await.map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AppError::not_found("attachment_not_found", "staged attachment not found")
        } else {
            AppError::Internal(format!("read staging file failed: {err}"))
        }
    })?;
    let _ = tokio::fs::remove_file(&entry.path).await;
    guard.disarm();

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(|err| AppError::Internal(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{build_router, config::Config, storage::{now_ms, Storage}};
    use axum::http::Method;
    use cli_manager_web_protocol::ServerToDeviceFrame;
    use tokio::sync::{mpsc, watch};
    use tower::ServiceExt;

    async fn setup_online_device_state(
        device_id: &str,
        token: &str,
    ) -> (AppState, watch::Sender<bool>) {
        let storage = Storage::open_memory().await.unwrap();
        storage.ensure_single_user("admin", "unused").await.unwrap();
        let user = storage
            .find_user_by_username("admin")
            .await
            .unwrap()
            .unwrap();
        storage
            .upsert_device_hello(device_id, "PC", "windows", "1.0", &[], None, None, None, None)
            .await
            .unwrap();
        sqlx::query("UPDATE devices SET user_id = ?, device_token_hash = ? WHERE id = ?")
            .bind(&user.id)
            .bind(auth::hash_secret(token))
            .bind(device_id)
            .execute(storage.pool())
            .await
            .unwrap();
        storage
            .create_browser_session(
                &auth::hash_secret("browser-token"),
                &user.id,
                now_ms() + auth::SESSION_TTL_MS,
            )
            .await
            .unwrap();

        let state = AppState::new(Config::test("unused.db".into()), storage);
        let (tx, _rx) = mpsc::channel::<ServerToDeviceFrame>(8);
        let (shutdown_tx, _shutdown_rx) = watch::channel(false);
        state
            .registry
            .register_device(
                device_id.to_string(),
                "conn-1".to_string(),
                tx,
                shutdown_tx.clone(),
            )
            .await;
        (state, shutdown_tx)
    }

    #[tokio::test]
    async fn large_upload_downloads_once_and_operations_stay_at_one_mib() {
        let (state, _guard) = setup_online_device_state("device-1", "device-secret").await;
        let router = build_router(state).unwrap();

        // > 2 MiB body (exceeds both global 1 MiB limit and Axum's 2 MiB DefaultBodyLimit)
        let payload = vec![b'Z'; 2 * 1024 * 1024 + 512];
        let upload_response = router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::POST)
                    .uri("/api/attachments/upload?deviceId=device-1&fileName=report.bin")
                    .header(header::HOST, "127.0.0.1:8787")
                    .header(header::ORIGIN, "http://127.0.0.1:8787")
                    .header(header::COOKIE, "cli_manager_session=browser-token")
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .body(Body::from(payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upload_response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(upload_response.into_body(), 4096)
            .await
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let upload_id = json["uploadId"].as_str().unwrap().to_string();
        assert_eq!(json["fileName"], "report.bin");
        assert_eq!(json["sizeBytes"], payload.len());

        // Reject wrong token without deleting staged file.
        let wrong_token = router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::GET)
                    .uri(format!("/api/device/attachments/{upload_id}?deviceId=device-1"))
                    .header(header::AUTHORIZATION, "Bearer wrong-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wrong_token.status(), StatusCode::UNAUTHORIZED);

        // Reject wrong deviceId without deleting staged file.
        let wrong_device = router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::GET)
                    .uri(format!("/api/device/attachments/{upload_id}?deviceId=device-other"))
                    .header(header::AUTHORIZATION, "Bearer device-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wrong_device.status(), StatusCode::UNAUTHORIZED);

        // Valid one-time download returns exact bytes and immediately removes staged file.
        let download_response = router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::GET)
                    .uri(format!("/api/device/attachments/{upload_id}?deviceId=device-1"))
                    .header(header::AUTHORIZATION, "Bearer device-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(download_response.status(), StatusCode::OK);
        let downloaded = axum::body::to_bytes(download_response.into_body(), MAX_ATTACHMENT_BYTES + 1)
            .await
            .unwrap();
        assert_eq!(downloaded.as_ref(), payload.as_slice());

        // Second attempt must 404.
        let second = router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::GET)
                    .uri(format!("/api/device/attachments/{upload_id}?deviceId=device-1"))
                    .header(header::AUTHORIZATION, "Bearer device-secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(second.status(), StatusCode::NOT_FOUND);

        // /api/operations must retain its 1 MiB limit.
        let oversized_op = router
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::POST)
                    .uri("/api/operations")
                    .header(header::HOST, "127.0.0.1:8787")
                    .header(header::ORIGIN, "http://127.0.0.1:8787")
                    .header(header::COOKIE, "cli_manager_session=browser-token")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(vec![b' '; 1024 * 1024 + 64]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(oversized_op.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }

    #[tokio::test]
    async fn upload_rejects_bad_origin_invalid_filename_and_exceeding_twenty_mib() {
        let (state, _guard) = setup_online_device_state("device-2", "device-secret").await;
        let router = build_router(state).unwrap();

        let missing_origin = router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::POST)
                    .uri("/api/attachments/upload?deviceId=device-2&fileName=ok.txt")
                    .header(header::COOKIE, "cli_manager_session=browser-token")
                    .body(Body::from("ok"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing_origin.status(), StatusCode::FORBIDDEN);

        let bad_name = router
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::POST)
                    .uri("/api/attachments/upload?deviceId=device-2&fileName=..%2Fevil.txt")
                    .header(header::HOST, "127.0.0.1:8787")
                    .header(header::ORIGIN, "http://127.0.0.1:8787")
                    .header(header::COOKIE, "cli_manager_session=browser-token")
                    .body(Body::from("ok"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_name.status(), StatusCode::BAD_REQUEST);

        let too_large = router
            .oneshot(
                axum::http::Request::builder()
                    .method(Method::POST)
                    .uri("/api/attachments/upload?deviceId=device-2&fileName=big.bin")
                    .header(header::HOST, "127.0.0.1:8787")
                    .header(header::ORIGIN, "http://127.0.0.1:8787")
                    .header(header::COOKIE, "cli_manager_session=browser-token")
                    .body(Body::from(vec![0u8; MAX_ATTACHMENT_BYTES + 1]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(too_large.status(), StatusCode::PAYLOAD_TOO_LARGE);
    }
}
