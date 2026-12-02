use serde::{Deserialize, Serialize};
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{AppHandle, State};
use uuid::Uuid;

use crate::commands::web_device::{
    self, SaveProfileRequest, WebDeviceManager, WebDeviceProfile, WebDeviceStatus,
};
use crate::commands::web_server::{
    self, WebServerConfig, WebServerManager, WebServerStatus, PASSWORD_ACCOUNT,
};

const LOCAL_DEVICE_READY_WAIT: Duration = Duration::from_millis(500);
const LOCAL_DEVICE_POLL_INTERVAL: Duration = Duration::from_millis(25);

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnableLocalWebRequest {
    pub bind: String,
    pub port: u16,
    #[serde(default)]
    pub preferred_interface: Option<String>,
    #[serde(default)]
    pub trusted_network: bool,
    #[serde(default)]
    pub allowed_origin: Option<String>,
    #[serde(default)]
    pub auto_start: bool,
    pub admin_username: String,
    #[serde(default)]
    pub admin_password: Option<String>,
    #[serde(default)]
    pub device_name: Option<String>,
    #[serde(default = "default_true")]
    pub upload_wallpaper: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalWebStatus {
    pub server: WebServerStatus,
    pub device: WebDeviceStatus,
}

pub(crate) fn is_loopback_device_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    reqwest::Url::parse(trimmed)
        .ok()
        .and_then(|url| url.host_str().map(web_device::is_loopback_host))
        .unwrap_or(false)
}

fn validate_option_b_password(
    configured: bool,
    admin_password: Option<&str>,
) -> Result<Option<String>, String> {
    let provided = admin_password
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty());
    if !configured && provided.is_none() {
        return Err("admin_password_required".to_string());
    }
    if provided.as_ref().is_some_and(|value| value.len() > 1024) {
        return Err("Web server admin password cannot exceed 1024 bytes".to_string());
    }
    Ok(provided)
}

fn default_device_name(requested: Option<&str>, existing: Option<&WebDeviceProfile>) -> String {
    if let Some(name) = requested.map(str::trim).filter(|value| !value.is_empty()) {
        return name.to_string();
    }
    if let Some(name) = existing
        .map(|profile| profile.name.trim())
        .filter(|value| !value.is_empty())
    {
        return name.to_string();
    }
    sysinfo::System::host_name()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "Desktop".to_string())
}

fn local_device_url_for_bind(ip: IpAddr, port: u16) -> String {
    format!(
        "ws://{}/ws/device",
        SocketAddr::new(
            if ip.is_ipv6() && (ip.is_loopback() || ip.is_unspecified()) {
                IpAddr::V6(std::net::Ipv6Addr::LOCALHOST)
            } else {
                IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)
            },
            port
        )
    )
}

fn compute_public_access_url(ip: IpAddr, port: u16, allowed_origin: Option<&str>) -> String {
    if let Some(origin) = allowed_origin.map(str::trim).filter(|value| !value.is_empty()) {
        return origin.to_string();
    }
    if !ip.is_loopback() {
        return format!("http://{}", SocketAddr::new(ip, port));
    }
    String::new()
}

/// Builds a `LocalAutoPair` from an already-configured local loopback profile and
/// existing keyring token so `web_server::auto_start` self-heals after DB resets.
pub(crate) fn build_existing_local_auto_pair() -> Option<cli_manager_web_server::config::LocalAutoPair>
{
    let profile = web_device::load_profile().ok().flatten()?;
    if !is_loopback_device_url(&profile.server_url) {
        return None;
    }
    let token = crate::credential_store::get(&web_device::token_account(&profile.client_id))
        .ok()
        .flatten()
        .filter(|value| !value.trim().is_empty())?;
    Some(cli_manager_web_server::config::LocalAutoPair {
        device_id: profile.client_id,
        machine_id: profile.machine_id,
        client_kind: profile.client_kind,
        name: profile.name,
        platform: std::env::consts::OS.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        device_token_hash: cli_manager_web_server::auth::hash_secret(&token),
    })
}

fn rollback_local_device_artifacts(
    previous_profile: Option<&WebDeviceProfile>,
    client_id: &str,
    minted_device_token: bool,
) {
    rollback_minted_token_with(minted_device_token, || {
        let _ = crate::credential_store::delete(&web_device::token_account(client_id));
    });
    match previous_profile {
        Some(profile) => {
            let _ = web_device::save_profile_file(profile);
        }
        None => {
            if let Ok(path) = web_device::profile_path() {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn resolve_or_mint_token_with<G, S>(
    existing_token: Option<String>,
    generate: G,
    save: S,
) -> Result<(String, bool), String>
where
    G: FnOnce() -> String,
    S: FnOnce(&str) -> Result<(), String>,
{
    if let Some(token) = existing_token.filter(|value| !value.trim().is_empty()) {
        return Ok((token, false));
    }
    let token = generate();
    save(&token)?;
    Ok((token, true))
}

fn rollback_minted_token_with<D>(minted: bool, delete: D)
where
    D: FnOnce(),
{
    if minted {
        delete();
    }
}

fn enable_local_blocking(
    app: AppHandle,
    server_manager: &WebServerManager,
    device_manager: WebDeviceManager,
    request: EnableLocalWebRequest,
) -> Result<LocalWebStatus, String> {
    let _lifecycle = server_manager.lock_lifecycle()?;
    let current_server = web_server::status(server_manager)?;
    if current_server.stopping {
        return Err("web_server_still_stopping".into());
    }

    let previous_server = web_server::load_config()?;
    let was_server_running = current_server.running;

    // Validate all inputs BEFORE mutating any config, keyring, or listener.
    let bind = request.bind.trim().to_string();
    let ip = bind
        .parse::<IpAddr>()
        .map_err(|_| "Web server bind address must be a valid IP address".to_string())?;
    let admin_username = request.admin_username.trim().to_string();
    if admin_username.is_empty() || admin_username.len() > 128 {
        return Err("Web server admin username must contain 1 to 128 bytes".to_string());
    }
    let configured = web_server::credential_exists()?;
    let new_admin_password =
        validate_option_b_password(configured, request.admin_password.as_deref())?;

    let allowed_origin = web_server::resolve_allowed_origin(
        &previous_server,
        ip,
        request.port,
        request.allowed_origin.as_deref(),
    )?;
    let preferred_interface =
        web_server::resolve_preferred_interface_for_ip(ip, request.preferred_interface.as_deref());
    let server_config = WebServerConfig {
        trusted_network: request.trusted_network,
        auto_start: request.auto_start,
        bind,
        port: request.port,
        admin_username,
        allowed_origin: allowed_origin.clone(),
        preferred_interface,
    };
    web_server::validate_config(&server_config)?;

    let local_device_url = local_device_url_for_bind(ip, server_config.port);
    let public_access_url =
        compute_public_access_url(ip, server_config.port, server_config.allowed_origin.as_deref());
    crate::web_daemon::normalize_device_url(&local_device_url, server_config.trusted_network)?;
    crate::web_daemon::normalize_public_url(&public_access_url, server_config.trusted_network)?;

    let previous_device_profile = web_device::load_profile()?;
    let device_name = default_device_name(
        request.device_name.as_deref(),
        previous_device_profile.as_ref(),
    );
    if device_name.len() > 128 {
        return Err("device name length must be between 1 and 128".to_string());
    }

    let previous_admin_password = if new_admin_password.is_some() {
        Some(crate::credential_store::get(PASSWORD_ACCOUNT)?)
    } else {
        None
    };

    // Preserve existing channel-specific client_id (Dev vs Release), or create & persist
    // initial profile before server startup so client_id stays identical across DB/keyring/daemon.
    let (client_id, machine_id) = match previous_device_profile.as_ref() {
        Some(existing) => (existing.client_id.clone(), existing.machine_id.clone()),
        None => {
            let client_id = Uuid::new_v4().to_string();
            let machine_id = crate::app_paths::machine_id()?;
            let initial_profile = WebDeviceProfile {
                server_url: local_device_url.clone(),
                trusted_network: server_config.trusted_network,
                public_access_url: crate::web_daemon::normalize_public_url(
                    &public_access_url,
                    server_config.trusted_network,
                )?,
                client_id: client_id.clone(),
                machine_id: machine_id.clone(),
                client_kind: web_device::client_kind().to_string(),
                name: device_name.clone(),
                auto_start: server_config.auto_start,
                upload_wallpaper: request.upload_wallpaper,
                capabilities: web_device::default_capabilities(),
            };
            web_device::save_profile_file(&initial_profile)?;
            (client_id, machine_id)
        }
    };

    // Reuse existing device token if present (never breaks switching Local <-> Remote),
    // otherwise mint a 32-byte random secret into OS keyring.
    let token_key = web_device::token_account(&client_id);
    let existing_token = crate::credential_store::get(&token_key)?;
    let (device_token, minted_device_token) = resolve_or_mint_token_with(
        existing_token,
        cli_manager_web_server::auth::random_token,
        |token| crate::credential_store::set(&token_key, token),
    )
    .map_err(|error| {
        rollback_local_device_artifacts(previous_device_profile.as_ref(), &client_id, false);
        error
    })?;

    let local_auto_pair = cli_manager_web_server::config::LocalAutoPair {
        device_id: client_id.clone(),
        machine_id,
        client_kind: web_device::client_kind().to_string(),
        name: device_name.clone(),
        platform: std::env::consts::OS.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        device_token_hash: cli_manager_web_server::auth::hash_secret(&device_token),
    };

    if let Err(error) = web_server::save_config(&server_config) {
        let rollback = web_server::restore_saved_config(&previous_server, None);
        rollback_local_device_artifacts(
            previous_device_profile.as_ref(),
            &client_id,
            minted_device_token,
        );
        return Err(format!(
            "save Web configuration failed: {error}; rollback: {}",
            rollback.err().as_deref().unwrap_or("ok")
        ));
    }

    if let Some(password) = new_admin_password.as_deref() {
        if let Err(error) = crate::credential_store::set(PASSWORD_ACCOUNT, password) {
            let rollback =
                web_server::restore_saved_config(&previous_server, previous_admin_password.as_ref());
            rollback_local_device_artifacts(
                previous_device_profile.as_ref(),
                &client_id,
                minted_device_token,
            );
            return Err(format!(
                "save Web credential failed: {error}; rollback: {}",
                rollback.err().as_deref().unwrap_or("ok")
            ));
        }
    }

    // Stop previous listener (if running) and start with embedded local_auto_pair.
    let start_result = if was_server_running {
        web_server::stop_locked(server_manager).and_then(|_| {
            web_server::start_locked_with_auto_pair(&app, server_manager, Some(local_auto_pair))
        })
    } else {
        web_server::start_locked_with_auto_pair(&app, server_manager, Some(local_auto_pair))
    };

    let server_status = match start_result {
        Ok(status) => status,
        Err(error) => {
            rollback_local_device_artifacts(
                previous_device_profile.as_ref(),
                &client_id,
                minted_device_token,
            );
            if let Err(rollback) =
                web_server::restore_saved_config(&previous_server, previous_admin_password.as_ref())
            {
                return Err(format!(
                    "apply Web server configuration failed: {error}; {rollback}"
                ));
            }
            if was_server_running {
                let rollback_error = web_server::start_locked(&app, server_manager).err();
                web_server::emit_status(&app, server_manager);
                return Err(match rollback_error {
                    Some(rollback_error) => format!(
                        "apply Web server configuration failed: {error}; restoring the previous listener also failed: {rollback_error}"
                    ),
                    None => format!(
                        "apply Web server configuration failed and the previous listener was restored: {error}"
                    ),
                });
            }
            web_server::emit_status(&app, server_manager);
            return Err(error);
        }
    };
    web_server::emit_status(&app, server_manager);

    // Sync local device profile to server's loopback URL & effective origin, then restart bridge.
    let device_public_url = if server_status.network_exposed || server_status.allowed_origin.is_some()
    {
        server_status.url.clone()
    } else {
        String::new()
    };
    web_device::web_device_save_profile_blocking(
        app.clone(),
        device_manager.clone(),
        SaveProfileRequest {
            server_url: server_status.local_device_url.clone(),
            trusted_network: server_status.trusted_network,
            public_access_url: device_public_url,
            name: device_name,
            auto_start: server_status.auto_start,
            upload_wallpaper: request.upload_wallpaper,
        },
    )?;

    let mut device_status =
        web_device::web_device_restart_blocking(app.clone(), device_manager.clone())?;

    // Brief bounded wait so loopback HelloOk { paired: true } lands before returning,
    // allowing instant QR / ready-bar rendering without polling flicker.
    let deadline = Instant::now() + LOCAL_DEVICE_READY_WAIT;
    while !(device_status.connected && device_status.paired) && Instant::now() < deadline {
        thread::sleep(LOCAL_DEVICE_POLL_INTERVAL);
        if let Ok(next) = web_device::web_device_get_status_blocking(device_manager.clone()) {
            device_status = next;
        } else {
            break;
        }
    }

    Ok(LocalWebStatus {
        server: server_status,
        device: device_status,
    })
}

fn disable_local_blocking(
    app: AppHandle,
    server_manager: &WebServerManager,
    device_manager: WebDeviceManager,
) -> Result<LocalWebStatus, String> {
    let _lifecycle = server_manager.lock_lifecycle()?;

    // Only disconnect web_device if its profile targets loopback; never disturb
    // a desktop connected to an independent remote standalone Web server.
    let should_stop_device = web_device::load_profile()?
        .is_some_and(|profile| is_loopback_device_url(&profile.server_url));
    let device_status = if should_stop_device {
        web_device::web_device_stop_blocking(app.clone(), device_manager)?
    } else {
        web_device::web_device_get_status_blocking(device_manager)?
    };

    let server_status = web_server::stop_locked(server_manager)?;
    web_server::emit_status(&app, server_manager);
    Ok(LocalWebStatus {
        server: server_status,
        device: device_status,
    })
}

#[tauri::command]
pub async fn web_remote_enable_local(
    app: AppHandle,
    server_manager: State<'_, WebServerManager>,
    device_manager: State<'_, WebDeviceManager>,
    request: EnableLocalWebRequest,
) -> Result<LocalWebStatus, String> {
    let device_manager = device_manager.inner().clone();
    let app_handle = app.clone();
    // Run blocking socket, keyring, and daemon control I/O off the UI/async worker pool.
    let _ = server_manager;
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let server_manager = app_handle.state::<WebServerManager>();
        enable_local_blocking(
            app_handle.clone(),
            server_manager.inner(),
            device_manager,
            request,
        )
    })
    .await
    .map_err(|err| format!("web remote enable worker failed: {err}"))?
}

#[tauri::command]
pub async fn web_remote_disable_local(
    app: AppHandle,
    server_manager: State<'_, WebServerManager>,
    device_manager: State<'_, WebDeviceManager>,
) -> Result<LocalWebStatus, String> {
    let device_manager = device_manager.inner().clone();
    let app_handle = app.clone();
    let _ = server_manager;
    tauri::async_runtime::spawn_blocking(move || {
        use tauri::Manager;
        let server_manager = app_handle.state::<WebServerManager>();
        disable_local_blocking(app_handle.clone(), server_manager.inner(), device_manager)
    })
    .await
    .map_err(|err| format!("web remote disable worker failed: {err}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn option_b_password_policy_requires_first_time_and_allows_empty_after_configured() {
        assert_eq!(
            validate_option_b_password(false, None).unwrap_err(),
            "admin_password_required"
        );
        assert_eq!(
            validate_option_b_password(false, Some("   ")).unwrap_err(),
            "admin_password_required"
        );
        assert_eq!(
            validate_option_b_password(false, Some("secret-123")).unwrap(),
            Some("secret-123".to_string())
        );

        assert_eq!(validate_option_b_password(true, None).unwrap(), None);
        assert_eq!(validate_option_b_password(true, Some("   ")).unwrap(), None);
        assert_eq!(
            validate_option_b_password(true, Some("new-pass")).unwrap(),
            Some("new-pass".to_string())
        );
        assert!(validate_option_b_password(true, Some(&"x".repeat(1025))).is_err());
    }

    #[test]
    fn loopback_device_url_detection_preserves_remote_wss_profiles() {
        assert!(is_loopback_device_url("ws://127.0.0.1:8787/ws/device"));
        assert!(is_loopback_device_url("ws://localhost:9090/ws/device"));
        assert!(is_loopback_device_url("ws://[::1]:8787/ws/device"));
        assert!(is_loopback_device_url("http://127.0.0.1:8787"));

        assert!(!is_loopback_device_url("wss://cli.example.com/ws/device"));
        assert!(!is_loopback_device_url("ws://192.168.1.20:8787/ws/device"));
        assert!(!is_loopback_device_url("ws://100.95.251.17:8787/ws/device"));
        assert!(!is_loopback_device_url(""));
        assert!(!is_loopback_device_url("not-a-url"));
    }

    #[test]
    fn token_resolution_and_rollback_preserve_existing_token_but_clean_newly_minted() {
        // Existing token: reused (minted = false) and NEVER deleted on rollback.
        let saved = Cell::new(false);
        let deleted = Cell::new(false);
        let (token, minted) = resolve_or_mint_token_with(
            Some("existing-remote-token".into()),
            || "should-not-mint".into(),
            |_| {
                saved.set(true);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(token, "existing-remote-token");
        assert!(!minted);
        assert!(!saved.get());
        rollback_minted_token_with(minted, || deleted.set(true));
        assert!(!deleted.get());

        // Missing token: minted (minted = true), persisted, and deleted on rollback.
        let saved = Cell::new(false);
        let deleted = Cell::new(false);
        let (token, minted) = resolve_or_mint_token_with(
            None,
            || "fresh-local-token".into(),
            |_| {
                saved.set(true);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(token, "fresh-local-token");
        assert!(minted);
        assert!(saved.get());
        rollback_minted_token_with(minted, || deleted.set(true));
        assert!(deleted.get());
    }
}
