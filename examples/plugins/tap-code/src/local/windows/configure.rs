//! Local service identity, listener changes and bounded recovery.
mod service;
use super::*;
use crate::lan::check_impact;
pub(crate) use service::{Ticket, run_service};
use std::{
    fs,
    io::{ErrorKind, Write},
    net::SocketAddrV4,
    os::windows::{ffi::OsStrExt, fs::MetadataExt},
    thread::sleep,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetFileInformationByHandle, ReplaceFileW,
    },
    UI::Shell::FOLDERID_RoamingAppData,
};

// Official pre-0.0.4 scripts/tap-code.ps1 (UTF-8, excluding BOM, LF).
pub(super) const MANAGEMENT_HASH: &str =
    "58254b56debfda4df32c8c58239e4ccd602df4107f983015625f20acf203976a";

pub(super) fn directory(path: &Path) -> Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "不支持重定向的内核目录"
    );
    Ok(file)
}

pub(super) fn regular(file: &File) -> Result<()> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is borrowed for this call; info is the matching output type.
    let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
    ensure!(
        ok != 0
            && info.nNumberOfLinks == 1
            && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && file.metadata()?.is_file(),
        "不支持链接或异常的内核文件"
    );
    Ok(())
}

pub(super) fn deploy_lock(root: &Path) -> Result<File> {
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(root.join(".deploy.lock"))
        .context("内核正在维护或无法获取部署锁")?;
    regular(&lock)?;
    Ok(lock)
}

fn management_script(instance: &Instance) -> Result<File> {
    let script = instance.image.with_file_name("tap-code.ps1");
    let active = instance.root.join("current").join(SERVER);
    ensure!(
        active.canonicalize().ok().as_ref() == Some(&instance.image),
        "无法确认当前安装版本，请使用官方工具配置"
    );
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(script)?;
    regular(&file)?;
    ensure!(file.metadata()?.len() < 256 * 1024, "管理脚本过大");
    let mut value = String::new();
    (&file).read_to_string(&mut value)?;
    let hash = Sha256::digest(
        value
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .as_bytes(),
    );
    ensure!(
        format!("{hash:x}") == MANAGEMENT_HASH,
        "管理脚本版本未验证，请使用官方工具"
    );
    Ok(file)
}

fn read_env(path: &Path) -> Result<Option<String>> {
    let file = match File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    regular(&file)?;
    ensure!(file.metadata()?.len() <= 1 << 20, "配置文件过大");
    let mut text = String::new();
    (&file).read_to_string(&mut text)?;
    ensure!(!text.contains('\0'), "配置文件格式不支持");
    Ok(Some(text))
}

fn updated(text: &str, before: SocketAddrV4, target: SocketAddrV4) -> Result<String> {
    const KEY: &str = "TAP_CODE_LISTEN";
    let mut result = String::with_capacity(text.len() + 48);
    let mut seen = false;
    if text.starts_with('\u{feff}') {
        result.push('\u{feff}');
    }
    for line in text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .split_inclusive('\n')
    {
        let contents = line.trim_end_matches(['\r', '\n']);
        ensure!(!contents.contains('\r'), "不支持旧版配置换行符");
        if let Some((key, value)) = contents.split_once('=')
            && key.trim().eq_ignore_ascii_case(KEY)
        {
            ensure!(!seen, "配置中有重复监听项，请先在官方工具核对");
            seen = true;
            let value = value.trim();
            let unquoted = ['"', '\'']
                .iter()
                .find_map(|q| value.strip_prefix(*q)?.strip_suffix(*q))
                .unwrap_or(value);
            ensure!(
                unquoted.is_empty() || unquoted.parse::<SocketAddrV4>().ok() == Some(before),
                "磁盘配置和运行地址不一致，未覆盖已有修改"
            );
            result.push_str(&format!("{KEY}={target}"));
            result.push_str(&line[contents.len()..]);
        } else {
            result.push_str(line);
        }
    }
    if !seen {
        let sep = if text.contains("\r\n") { "\r\n" } else { "\n" };
        if !text.is_empty() && !text.ends_with('\n') {
            result.push_str(sep);
        }
        result.push_str(&format!("{KEY}={target}{sep}"));
    }
    ensure!(result.len() <= 1 << 20, "配置文件过大");
    Ok(result)
}

// All writers hold the official .deploy.lock. A stale rollback must never replace
// an unrelated edit made while the service was restarting.
fn replace(path: &Path, expected: Option<&str>, next: Option<&str>) -> Result<()> {
    ensure!(
        read_env(path)?.as_deref() == expected,
        "配置已被其他程序更改，未覆盖"
    );
    let Some(next) = next else {
        return Ok(fs::remove_file(path)?);
    };
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("缺少配置目录")?)?;
    tmp.write_all(next.as_bytes())?;
    tmp.as_file().sync_all()?;
    if expected.is_none() {
        tmp.persist_noclobber(path)?;
        return Ok(());
    }
    let tmp = tmp.into_temp_path();
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let dest = wide(path);
    let data = wide(&tmp);
    // SAFETY: both buffers are NUL-terminated. ReplaceFile keeps the existing ACL.
    let ok = unsafe {
        ReplaceFileW(
            dest.as_ptr(),
            data.as_ptr(),
            std::ptr::null(),
            0,
            null_mut(),
            null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

impl LocalCore {
    fn address(&self, ip: Option<Ipv4Addr>) -> Result<SocketAddrV4> {
        let lo = self
            .base
            .strip_prefix("http://")
            .context("不是本机内核")?
            .parse::<SocketAddrV4>()?;
        ensure!(
            lo.ip() == &Ipv4Addr::LOCALHOST && lo.port() != 0,
            "不是本机内核"
        );
        Ok(SocketAddrV4::new(
            ip.unwrap_or(Ipv4Addr::LOCALHOST),
            lo.port(),
        ))
    }

    fn verified(&self, client: &Client) -> Result<()> {
        ensure!(client.base == self.base, "已连接的内核不是此电脑的受管实例");
        self.check_running()?;
        let info = client.info()?;
        ensure!(
            info["backendId"].as_str().is_some_and(|s| !s.is_empty()),
            "缺少内核身份"
        );
        ensure!(
            info["listenAddress"] == self.address(self.lan)?.to_string(),
            "监听状态与内核报告不符"
        );
        self.check_running()
    }
}

struct Backup {
    old: Option<String>,
    next: String,
}

pub(crate) struct Operation {
    root: PathBuf,
    env_path: PathBuf,
    before: Option<LocalCore>,
    expected: SocketAddrV4,
    backup: Option<Backup>,
    live: Vec<String>,
    stop: bool,
    recovering: bool,
    applied: bool,
}

fn paths() -> Result<(PathBuf, PathBuf)> {
    let root = known_folder(&FOLDERID_LocalAppData)
        .context("Missing LocalAppData")?
        .join("tap-code");
    let cfg = known_folder(&FOLDERID_RoamingAppData)
        .context("Missing AppData")?
        .join("tap-code");
    directory(&root)?;
    directory(&cfg)?;
    Ok((root, cfg.join("server.env")))
}

fn configured(value: &str) -> Result<SocketAddrV4> {
    let mut addr = None;
    for line in value.trim_start_matches('\u{feff}').lines() {
        if let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("TAP_CODE_LISTEN")
        {
            ensure!(addr.is_none(), "监听设置重复 / Duplicate listener");
            addr = Some(
                value
                    .trim()
                    .trim_matches(['\'', '"'])
                    .parse::<SocketAddrV4>()
                    .context("监听地址不受支持 / Unsupported listener")?,
            );
        }
    }
    // pre-0.0.4 Invoke-TapStartBackend default, only when server.env omits the key.
    let addr = addr.unwrap_or(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 3001));
    Ok(addr)
}

fn validate_listener(addr: SocketAddrV4) -> Result<SocketAddrV4> {
    let ip = *addr.ip();
    ensure!(
        addr.port() != 0
            && (ip == Ipv4Addr::LOCALHOST
                || ((ip.is_private() || shared_range(ip))
                    && crate::lan::interfaces().iter().any(|(a, _)| *a == ip))),
        "监听网卡不可用或不是受信任地址 / Listener not local or unavailable"
    );
    Ok(addr)
}

pub(crate) fn offline() -> Result<SocketAddrV4> {
    let (root, path) = paths()?;
    ensure!(
        discover_at(&root).is_none(),
        "内核已在运行 / Already online"
    );
    let image = managed_image(&root, &root.join("current").join(SERVER))
        .context("未发现受管内核 / Managed Core not found")?;
    service::image(&image)?;
    // A saved tunnel can be offline. It is not authority to bind that address.
    saved_listener(read_env(&path)?.as_deref().unwrap_or_default())
}

fn saved_listener(text: &str) -> Result<SocketAddrV4> {
    let saved = configured(text)?;
    let ip = *saved.ip();
    ensure!(
        saved.port() != 0 && (ip == Ipv4Addr::LOCALHOST || ip.is_private() || shared_range(ip)),
        "监听地址不受支持 / Unsupported listener"
    );
    Ok(saved)
}

impl Operation {
    pub fn stop(core: LocalCore, c: &Client) -> Result<()> {
        let (root, path) = paths()?;
        Self::prepare_at(root, path, core, c, None, true)?.execute(Some(c))
    }

    fn prepare_at(
        root: PathBuf,
        path: PathBuf,
        core: LocalCore,
        c: &Client,
        change: Option<Option<Ipv4Addr>>,
        stop: bool,
    ) -> Result<Self> {
        ensure!(
            core.instance.root == root && core.base == c.base,
            "Wrong instance"
        );
        // No side effects here. invoke() verifies the pinned release, client
        // and current sessions under the deployment lock before any write.
        let before = core.address(core.lan)?;
        let expected = core.address(change.unwrap_or(core.lan))?;
        core.check_running()?;
        let old = read_env(&path)?;
        if !stop {
            ensure!(
                configured(old.as_deref().unwrap_or(""))? == before,
                "原监听设置已变化 / Listener changed"
            );
            if change.is_none() {
                validate_listener(before)?;
            }
        }
        let backup = if let Some(ip) = change {
            ensure!(ip != core.lan, "监听已变更 / Listener changed");
            if let Some(ip) = ip {
                ensure!(
                    (ip.is_private() || shared_range(ip))
                        && crate::lan::interfaces().iter().any(|(a, _)| *a == ip),
                    "所选网卡不可用 / Adapter unavailable"
                );
                let table = listeners().context("无法检查监听端口")?;
                ensure!(
                    !sockets(&table)
                        .context("无法读取监听状态")?
                        .any(|(_, addr, p)| p == expected.port()
                            && (addr.is_unspecified() || addr == ip)),
                    "目标端口被占用 / Port busy"
                );
            }
            let next = updated(old.as_deref().unwrap_or_default(), before, expected)?;
            Some(Backup { old, next })
        } else {
            None
        };
        Ok(Self {
            root,
            env_path: path,
            before: Some(core),
            expected,
            backup,
            live: vec![],
            stop,
            recovering: false,
            applied: false,
        })
    }

    fn execute(&mut self, c: Option<&Client>) -> Result<()> {
        let result = self.invoke(c);
        if result.is_err() && !self.applied {
            return result;
        }
        if !self.complete(c, result.err().map(|e| e.to_string()))? {
            // Only a confirmed, failed listener change may retry with the original configuration.
            let retry = self.invoke(c);
            self.complete(c, retry.err().map(|e| e.to_string()))?;
        }
        Ok(())
    }

    fn verify_sessions(&self, new: &LocalCore, c: &Client) -> Result<()> {
        new.verified(c)?;
        if !self.live.is_empty() {
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                let rows = c.get("/sessions")?;
                if rows.as_array().is_some_and(|rows| {
                    self.live.iter().all(|id| {
                        rows.iter()
                            .any(|s| s["id"] == *id && s["status"] == "running")
                    })
                }) {
                    break;
                }
                ensure!(
                    Instant::now() < deadline,
                    "已重启，但部分会话未恢复 / Some sessions did not reconnect"
                );
                sleep(Duration::from_millis(250));
            }
        }
        Ok(())
    }

    fn complete(&mut self, c: Option<&Client>, error: Option<String>) -> Result<bool> {
        let current = discover_at(&self.root);
        let failed = error.is_some();
        let detail = error
            .as_deref()
            .unwrap_or("未核实服务状态 / Service unavailable");
        if self.stop {
            let before = self.before.as_ref().context("Missing instance")?;
            ensure!(
                !failed && current.is_none() && process_image(before.instance.pid).is_none(),
                "停止未确认 / Stop unconfirmed: {detail}"
            );
            return Ok(true);
        }
        if let Some(new) = current.as_ref()
            && new.address(new.lan)? == self.expected
            && self.before.as_ref().is_none_or(|b| {
                new.instance != b.instance && new.instance.image == b.instance.image
            })
            && new.can_manage()
            && service::healthy(new)
        {
            if self.before.is_some() {
                let c = c.context("连接已失效 / Connection expired")?;
                self.verify_sessions(new, c)?;
            }
            ensure!(
                !failed,
                "服务已启动，但管理操作未完成 / Check service operation: {detail}"
            );
            ensure!(
                !self.recovering,
                "切换失败，已恢复原配置与服务 / Change failed; original service restored"
            );
            return Ok(true);
        }
        if self.applied
            && let Some(backup) = self.backup.take()
        {
            let _lock = deploy_lock(&self.root)?;
            let now = read_env(&self.env_path)?;
            if now.as_deref() != backup.old.as_deref() {
                replace(&self.env_path, Some(&backup.next), backup.old.as_deref())
                    .context("配置有并发修改，未覆盖 / Cannot safely roll back")?;
            }
            if failed
                && !self.recovering
                && current.is_none()
                && self
                    .before
                    .as_ref()
                    .is_some_and(|b| process_image(b.instance.pid).is_none())
            {
                self.recovering = true;
                let before = self.before.as_ref().context("Missing original instance")?;
                self.expected = before.address(before.lan)?;
                return Ok(false);
            }
            bail!("已恢复原配置，请核对运行状态 / Settings restored: {detail}");
        }
        bail!("未确认内核状态 / Core not verified: {detail}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cold_start_requires_a_known_listener() {
        assert_eq!(
            configured("TAP_CODE_LISTEN=127.0.0.1:18973")
                .unwrap()
                .port(),
            18973
        );
        for v in ["0.0.0.0:3100", "127.0.0.1:0", "8.8.8.8:80", "invalid"] {
            assert!(
                configured(&format!("TAP_CODE_LISTEN={v}"))
                    .and_then(validate_listener)
                    .is_err()
            );
        }
    }

    #[test]
    fn editing_keeps_bom_comments_unknown_keys_and_line_endings() {
        let before = "127.0.0.1:44321".parse().unwrap();
        let target = "192.168.7.9:44321".parse().unwrap();
        let original = "\u{feff}# note\r\n Tap_Code_Listen = '127.0.0.1:44321'\r\nX=untouched\r\n;TAP_CODE_LISTEN=disabled";
        let after = updated(original, before, target).unwrap();
        assert_eq!(
            after,
            "\u{feff}# note\r\nTAP_CODE_LISTEN=192.168.7.9:44321\r\nX=untouched\r\n;TAP_CODE_LISTEN=disabled"
        );
        assert_eq!(
            updated("A=B", before, target).unwrap(),
            "A=B\nTAP_CODE_LISTEN=192.168.7.9:44321\n"
        );
        assert!(updated(&after, before, target).is_err());
        assert!(updated("TAP_CODE_LISTEN=\ntap_code_listen=", before, target).is_err());
    }

    #[test]
    fn isolated_config_roundtrip_locks_rejects_links_and_preserves_concurrent_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("server.env");
        let _dir = directory(root).unwrap();
        let _lock = deploy_lock(root).unwrap();
        assert!(deploy_lock(root).is_err());
        let old = "KEY=original";
        let proposed = "KEY=original\nTAP_CODE_LISTEN=192.168.1.2:31003";
        replace(&path, None, Some(old)).unwrap();
        replace(&path, Some(old), Some(proposed)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), proposed);
        replace(&path, Some(proposed), Some(old)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        assert!(replace(&path, Some(proposed), None).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        let link = root.join("other");
        fs::hard_link(&path, &link).unwrap();
        assert!(replace(&path, Some(old), Some(proposed)).is_err());
        assert_eq!(fs::read_to_string(&link).unwrap(), old);
        fs::remove_file(link).unwrap();
        replace(&path, Some(old), None).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn cannot_restart_if_running_session_might_be_lost() {
        assert!(
            check_impact(&json!([{"status":"running","restartEnds":false},{"status":"exited"},{"status":"interrupted"}]))
                .is_ok()
        );
        for item in [
            json!([{"status":"running","restartEnds":true}]),
            json!([{"status":"running","restartEnds":null}]),
            json!([{}]),
            json!(null),
        ] {
            assert!(check_impact(&item).is_err());
        }
    }
}
