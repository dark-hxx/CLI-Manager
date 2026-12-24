//! Only the already-authorized, locally managed Core can restart itself.
//! The plugin never launches a replacement server or touches firewall rules.
use super::*;
use crate::lan::check_impact;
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
const MANAGEMENT_HASH: &str = "58254b56debfda4df32c8c58239e4ccd602df4107f983015625f20acf203976a";
const RESTART: &str = "/system/service/restart";

fn directory(path: &Path) -> Result<File> {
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

fn regular(file: &File) -> Result<()> {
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

fn deploy_lock(root: &Path) -> Result<File> {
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

fn finished_restart(status: &serde_json::Value, started: u64) -> bool {
    let job = &status["job"];
    job["kind"] == "restart"
        && job["startedAt"].as_u64() == Some(started)
        && job["running"] == false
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

    fn request_restart(&self, client: &Client) -> Result<Option<u64>> {
        self.check_running()?;
        let reply = client
            .post(RESTART, serde_json::json!({}))
            .context("无法确认内核已接受重启请求")?;
        let job = &reply["job"];
        Ok(if job["kind"] == "restart" {
            job["startedAt"].as_u64()
        } else {
            None
        })
    }

    fn reconnected(&self, client: &Client, target: Option<Ipv4Addr>, job: Option<u64>) -> bool {
        let deadline = Instant::now() + Duration::from_secs(35);
        let mut next_check = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            sleep(Duration::from_millis(350));
            if let Some(new) = discover_at(&self.instance.root)
                && new.instance != self.instance
                && new.instance.image == self.instance.image
                && new.lan == target
                && new.verified(client).is_ok()
            {
                return true;
            }
            // A restart request being accepted is not proof that the worker
            // restarted Core. Match this job, and only query the old instance.
            if let Some(started) = job
                && Instant::now() >= next_check
            {
                next_check = Instant::now() + Duration::from_secs(2);
                if self.check_running().is_ok()
                    && client
                        .get("/system/update")
                        .is_ok_and(|s| finished_restart(&s, started))
                    && self.check_running().is_ok()
                {
                    break;
                }
            }
        }
        false
    }

    pub fn configure(
        &self,
        client: &Client,
        ip: Option<Ipv4Addr>,
        report: &impl Fn(crate::lan::Step),
    ) -> Result<()> {
        use crate::lan::Step;
        let root = &self.instance.root;
        let config = known_folder(&FOLDERID_RoamingAppData)
            .context("找不到当前用户配置目录")?
            .join("tap-code");
        let path = config.join("server.env");
        let _root = directory(root)?;
        let _config = directory(&config)?;
        let _verified = tested_image(&self.instance.image).context("此内核版本不支持修改监听")?;
        let _script = management_script(&self.instance)?;
        self.verified(client)?;
        if self.lan == ip {
            return Ok(());
        }
        check_impact(&client.get("/sessions")?)?;
        let before = self.address(self.lan)?;
        let target = self.address(ip)?;
        let lock = deploy_lock(root)?;
        if let Some(ip) = ip {
            ensure!(
                (ip.is_private() || shared_range(ip))
                    && crate::lan::interfaces().iter().any(|(addr, _)| *addr == ip),
                "所选可信网卡已不可用，请重新检测"
            );
            let table = listeners().context("无法检查监听端口")?;
            let occupied = sockets(&table)
                .context("无法读取监听状态")?
                .any(|(_, addr, p)| p == target.port() && (addr.is_unspecified() || addr == ip));
            ensure!(!occupied, "网卡上的该端口已被占用");
        }
        self.check_running()?;
        let old = read_env(&path)?;
        let next = updated(old.as_deref().unwrap_or_default(), before, target)?;
        replace(&path, old.as_deref(), Some(&next))?;
        let restore = || {
            replace(&path, Some(&next), old.as_deref())
                .context("无法安全回滚，请立即在官方工具检查监听配置")
        };
        report(Step::Restart);
        let job = match self.request_restart(client) {
            Ok(job) => job,
            Err(err) => {
                restore()?;
                bail!("{err}，已恢复原配置，请刷新核对");
            }
        };
        // The official restart worker acquires .deploy.lock itself.
        drop(lock);
        report(Step::Verify);
        if self.reconnected(client, ip, job) {
            return Ok(());
        }
        report(Step::Recover);
        // The official script can spend up to 25 seconds waiting for health
        // and another 10 seconds waiting for a logon task to start.
        let deadline = Instant::now() + Duration::from_secs(12);
        let lock = loop {
            match deploy_lock(root) {
                Ok(lock) => break lock,
                Err(_) if Instant::now() < deadline => sleep(Duration::from_millis(250)),
                Err(_) => bail!("重启未完成，部署锁仍被占用。请立即在官方工具核对监听"),
            }
        };
        if let Some(new) = discover_at(root)
            && new.instance.image == self.instance.image
            && new.lan == ip
            && new.verified(client).is_ok()
        {
            return Ok(());
        }
        restore()?;
        if let Some(new) = discover_at(root)
            && new.instance.image == self.instance.image
            && new.verified(client).is_ok()
        {
            if new.lan == self.lan {
                bail!(
                    "内核仍监听 {before}，未切换到 {target}。原配置已恢复；请在 Tap Code 官方桌面端的局域网设置中切换，再回来配对。"
                );
            }
            if client
                .get("/sessions")
                .is_ok_and(|v| check_impact(&v).is_ok())
                && let Ok(recovery_job) = new.request_restart(client)
            {
                drop(lock);
                if new.reconnected(client, self.lan, recovery_job) {
                    bail!("切换失败，已恢复原监听并核实内核身份");
                }
            }
        }
        bail!("已恢复原配置，无法确认运行状态。请使用官方工具重新启动内核并核对监听范围。")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_finished_matching_restart_can_end_wait_early() {
        let mut s = json!({"job":{"kind":"restart","startedAt":10,"running":false}});
        assert!(finished_restart(&s, 10));
        assert!(!finished_restart(&s, 9));
        s["job"]["running"] = json!(true);
        assert!(!finished_restart(&s, 10));
        s["job"]["running"] = json!(false);
        s["job"]["kind"] = json!("apply");
        assert!(!finished_restart(&s, 10));
        assert!(!finished_restart(&json!({}), 10));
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
            check_impact(&json!([{"status":"running","restartEnds":false},{"status":"exited"}]))
                .is_ok()
        );
        for item in [
            json!([{"status":"running","restartEnds":true}]),
            json!([{"status":"running"}]),
            json!([{}]),
            json!(null),
        ] {
            assert!(check_impact(&item).is_err());
        }
    }
}
