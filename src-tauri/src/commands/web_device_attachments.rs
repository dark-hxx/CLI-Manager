use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::commands::fs::{
    ensure_attachment_dir, sanitize_attachment_file_name, unique_attachment_target,
};

pub const MAX_STAGED_ATTACHMENT_BYTES: u64 = 20 * 1024 * 1024;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StagedAttachmentResult {
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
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
            let _ = fs::remove_file(path);
        }
    }
}

fn validate_upload_id(upload_id: &str) -> Result<(), String> {
    if upload_id.is_empty()
        || upload_id.len() > 64
        || !upload_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err("invalid_upload_id".into());
    }
    Ok(())
}

fn build_download_url(
    server_url: &str,
    trusted_network: bool,
    upload_id: &str,
    client_id: &str,
) -> Result<reqwest::Url, String> {
    let socket_url = crate::web_daemon::normalize_device_url(server_url, trusted_network)?;
    let mut url = reqwest::Url::parse(&socket_url).map_err(|_| "invalid server URL")?;
    let http_scheme = if url.scheme() == "wss" {
        "https"
    } else {
        "http"
    };
    url.set_scheme(http_scheme)
        .map_err(|_| "invalid server URL")?;
    url.set_path(&format!("/api/device/attachments/{upload_id}"));
    url.set_query(None);
    url.set_fragment(None);
    url.query_pairs_mut().append_pair("deviceId", client_id);
    Ok(url)
}

async fn download_staged_attachment_from_url(
    url: reqwest::Url,
    token: &str,
    data_dir: &Path,
    file_name: &str,
) -> Result<StagedAttachmentResult, String> {
    let client = reqwest::Client::builder()
        .timeout(DOWNLOAD_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| format!("attachment_download_init_failed: {err}"))?;
    let mut response = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|err| format!("attachment_download_unreachable: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "attachment_download_failed:{}",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|len| len > MAX_STAGED_ATTACHMENT_BYTES)
    {
        return Err("attachment_too_large".into());
    }

    let attachments_dir = ensure_attachment_dir(data_dir)?;
    let sanitized_name = sanitize_attachment_file_name(file_name);
    let temp_path = attachments_dir.join(format!(".staging-{}.tmp", Uuid::new_v4()));
    let mut guard = TempPathGuard::new(temp_path.clone());
    let mut file = tokio::fs::File::create(&temp_path)
        .await
        .map_err(|err| format!("write_file_failed: {err}"))?;

    let mut size_bytes: u64 = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| format!("attachment_download_stream_failed: {err}"))?
    {
        size_bytes = size_bytes.saturating_add(chunk.len() as u64);
        if size_bytes > MAX_STAGED_ATTACHMENT_BYTES {
            return Err("attachment_too_large".into());
        }
        file.write_all(&chunk)
            .await
            .map_err(|err| format!("write_file_failed: {err}"))?;
    }
    file.flush()
        .await
        .map_err(|err| format!("write_file_failed: {err}"))?;
    drop(file);

    let target = unique_attachment_target(&attachments_dir, &sanitized_name)?;
    fs::rename(&temp_path, &target).map_err(|err| format!("write_file_failed: {err}"))?;
    guard.disarm();

    let final_name = target
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or(&sanitized_name)
        .to_string();
    Ok(StagedAttachmentResult {
        path: target.to_string_lossy().into_owned(),
        file_name: final_name,
        size_bytes,
    })
}

pub(crate) async fn download_staged_attachment(
    upload_id: String,
    file_name: String,
) -> Result<StagedAttachmentResult, String> {
    validate_upload_id(&upload_id)?;
    let profile = super::load_profile()?.ok_or("web device profile is not configured")?;
    let url = build_download_url(
        &profile.server_url,
        profile.trusted_network,
        &upload_id,
        &profile.client_id,
    )?;
    let token = crate::credential_store::get(&super::token_account(&profile.client_id))?
        .ok_or("web device is not paired")?;
    let data_dir = crate::app_paths::cli_manager_data_dir()?;
    download_staged_attachment_from_url(url, &token, &data_dir, &file_name).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_http_once(
        status_line: &'static str,
        body: Vec<u8>,
        content_length_override: Option<u64>,
    ) -> (std::net::SocketAddr, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let request_text = String::from_utf8_lossy(&buf[..n]).to_string();
            let len = content_length_override.unwrap_or(body.len() as u64);
            let headers = format!(
                "HTTP/1.1 {status_line}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
            );
            let _ = socket.write_all(headers.as_bytes()).await;
            if !body.is_empty() {
                let _ = socket.write_all(&body).await;
            }
            let _ = socket.shutdown().await;
            request_text
        });
        (addr, handle)
    }

    #[test]
    fn validate_upload_id_rejects_traversal_and_special_chars() {
        assert!(validate_upload_id("550e8400-e29b-41d4-a716-446655440000").is_ok());
        assert!(validate_upload_id("upload_123").is_ok());
        for bad in ["", "../id", "a/b", "a\\b", "id?x=1", "id#frag", &"a".repeat(65)] {
            assert_eq!(validate_upload_id(bad).unwrap_err(), "invalid_upload_id");
        }
    }

    #[tokio::test]
    async fn staged_download_saves_sanitized_unique_file_with_bearer_auth() {
        let tmp = TempDir::new().unwrap();
        let (addr, req_handle) = spawn_http_once("200 OK", b"hello-attachment".to_vec(), None).await;
        let url = build_download_url(
            &format!("http://{addr}"),
            true,
            "upload-abc",
            "device-1",
        )
        .unwrap();

        let first = download_staged_attachment_from_url(
            url.clone(),
            "secret-token",
            tmp.path(),
            "../my report?.txt",
        )
        .await
        .unwrap();
        let req_text = req_handle.await.unwrap();
        assert!(req_text.contains("GET /api/device/attachments/upload-abc?deviceId=device-1"));
        assert!(req_text.contains("authorization: Bearer secret-token") || req_text.contains("Authorization: Bearer secret-token"));
        assert_eq!(first.file_name, "my_report_.txt");
        assert_eq!(first.size_bytes, 16);
        assert_eq!(fs::read(&first.path).unwrap(), b"hello-attachment");

        let (addr2, _) = spawn_http_once("200 OK", b"second".to_vec(), None).await;
        let url2 = build_download_url(&format!("http://{addr2}"), true, "upload-def", "device-1").unwrap();
        let second = download_staged_attachment_from_url(url2, "secret-token", tmp.path(), "../my report?.txt")
            .await
            .unwrap();
        assert_eq!(second.file_name, "my_report_-1.txt");
        assert_eq!(fs::read(&second.path).unwrap(), b"second");
    }

    #[tokio::test]
    async fn staged_download_rejects_oversized_and_http_errors_without_leaving_files() {
        let tmp = TempDir::new().unwrap();
        let (addr, _) = spawn_http_once("200 OK", Vec::new(), Some(MAX_STAGED_ATTACHMENT_BYTES + 1)).await;
        let url = build_download_url(&format!("http://{addr}"), true, "upload-big", "device-1").unwrap();
        let err = download_staged_attachment_from_url(url, "secret-token", tmp.path(), "big.bin")
            .await
            .unwrap_err();
        assert_eq!(err, "attachment_too_large");

        let (addr2, _) = spawn_http_once("404 Not Found", Vec::new(), Some(0)).await;
        let url2 = build_download_url(&format!("http://{addr2}"), true, "upload-missing", "device-1").unwrap();
        let err2 = download_staged_attachment_from_url(url2, "secret-token", tmp.path(), "missing.bin")
            .await
            .unwrap_err();
        assert_eq!(err2, "attachment_download_failed:404");
        assert!(!tmp.path().join("attachments").exists());
    }
}
