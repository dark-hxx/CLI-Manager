//! Service policy lives in the plugin; the desktop only invokes this same package.
use super::super::deployment::{
    self,
    tools::{checked_command, powershell},
};
use super::*;

pub(super) fn image(path: &Path) -> Result<File> {
    let version = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str());
    let file = deployment::checked_image(path, version.context("Missing version")?)?;
    regular(&file)?;
    Ok(file)
}

impl LocalCore {
    pub fn can_manage(&self) -> bool {
        image(&self.instance.image).is_ok()
    }
}

pub(super) fn healthy(core: &LocalCore) -> bool {
    let Ok(client) = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
    else {
        return false;
    };
    let Ok(res) = client
        .get(format!("{}/healthz", core.base))
        .send()
        .and_then(|r| r.error_for_status())
    else {
        return false;
    };
    serde_json::from_reader::<_, serde_json::Value>(res.take(4096))
        .is_ok_and(|v| v["ok"] == true && v["pid"] == core.instance.pid)
}

fn frozen(path: &Path, max: u64) -> Result<File> {
    let f = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    regular(&f)?;
    ensure!(f.metadata()?.len() <= max, "Unexpected management file");
    Ok(f)
}

impl Operation {
    pub(super) fn invoke(&mut self, client: Option<&Client>) -> Result<()> {
        self.invoke_version(client, None)
    }

    fn invoke_version(&mut self, client: Option<&Client>, required: Option<&str>) -> Result<()> {
        let root = &self.root;
        let local = root.parent().context("Missing installation")?;
        let config = self.env_path.parent().context("Missing settings")?;
        let roaming = config.parent().context("Missing AppData")?;
        ensure!(
            local.join("tap-code") == *root && roaming.join("tap-code/server.env") == self.env_path,
            "Wrong installation"
        );
        let _dirs = [
            directory(root)?,
            directory(config)?,
            directory(&root.join("data"))?,
            directory(&root.join("releases"))?,
        ];
        let _lock = deploy_lock(root)?;
        deployment::validate_marker(root, "tap-code")?;
        let mut version = String::new();
        let mut pointer = frozen(&root.join("current.txt"), 120)?;
        pointer.read_to_string(&mut version)?;
        ensure!(
            deployment::valid_version(version.trim())
                && required.is_none_or(|v| v == version.trim()),
            "不支持的内核版本 / Unsupported version"
        );
        let release = root.join("releases").join(version.trim());
        let _release = directory(&release)?;
        let exe = release.join(SERVER);
        let canonical = exe.canonicalize()?;
        let _image = image(&exe)?;
        let probe = Instance {
            root: root.clone(),
            image: canonical.clone(),
            pid: 0,
            created: 0,
        };
        let _script = management_script(&probe)?;
        let manager = release.join("tap-code.ps1");
        let record = root.join("data/server.pid");
        if record.try_exists()? {
            let pid_file = frozen(&record, 8192)?;
            if self.before.is_none() && self.backup.is_some() {
                let prior: Record = serde_json::from_reader(pid_file)
                    .context("无法核对原进程 / Cannot verify previous instance")?;
                ensure!(
                    process_image(prior.pid).is_none(),
                    "请先核对运行实例 / Check existing instance first"
                );
            }
        } else {
            ensure!(
                fs::symlink_metadata(&record).is_err_and(|e| e.kind() == ErrorKind::NotFound),
                "Invalid pid record"
            );
        }
        let step = |verb: &str| -> Result<()> {
            let mut cmd = powershell(local, roaming)?;
            cmd.arg("-File")
                .arg(&manager)
                .args(["--name", "tap-code", verb])
                .current_dir(root.join("data"));
            // Only the independent service entry has real Windows paths.
            // The ordinary panel worker can stop, but never launches the server.
            if verb == "start" {
                for key in [
                    "SystemDrive",
                    "USERNAME",
                    "USERDOMAIN",
                    "USERPROFILE",
                    "HOMEDRIVE",
                    "HOMEPATH",
                    "TEMP",
                    "TMP",
                    "ProgramFiles",
                    "ProgramFiles(x86)",
                    "ProgramW6432",
                    "ProgramData",
                    "ALLUSERSPROFILE",
                    "OS",
                    "PROCESSOR_ARCHITECTURE",
                    "NUMBER_OF_PROCESSORS",
                    "PATH",
                    "PATHEXT",
                    "COMPUTERNAME",
                    "ComSpec",
                ] {
                    if let Some(value) = std::env::var_os(key) {
                        cmd.env(key, value);
                    }
                }
            }
            checked_command(cmd, verb)
        };
        if let Some(before) = self.before.as_ref().filter(|_| !self.recovering) {
            ensure!(
                before.instance.image == canonical,
                "服务版本已变化 / Installation changed"
            );
            let c = client.context("Missing connection")?;
            before.verified(c)?;
            let rows = c.get("/sessions")?;
            check_impact(&rows)?;
            self.live = rows
                .as_array()
                .context("Missing sessions")?
                .iter()
                .filter(|s| s["status"] == "running")
                .map(|s| crate::core::key(&s["id"]).map(str::to_owned))
                .collect::<Result<Vec<_>>>()?;
        } else {
            ensure!(
                discover_at(root).is_none(),
                "服务已在运行 / Already running"
            );
            if self.before.is_none() && self.backup.is_some() {
                check_start_port(self.expected)?;
            }
        }
        if let Some(backup) = &self.backup {
            replace(&self.env_path, backup.old.as_deref(), Some(&backup.next))?;
            self.applied = true;
        }
        let _env = if self.env_path.try_exists()? {
            Some(frozen(&self.env_path, 1 << 20)?)
        } else {
            None
        };
        if !self.stop {
            let cfg = read_env(&self.env_path)?.unwrap_or_default();
            ensure!(
                validate_listener(configured(&cfg)?)? == self.expected,
                "监听地址已变化 / Listener changed"
            );
        }
        if let Some(before) = self.before.as_ref().filter(|_| !self.recovering) {
            before.check_running()?;
            step("stop")?;
            ensure!(
                process_image(before.instance.pid).is_none(),
                "旧服务未结束 / Old service still running"
            );
        }
        if !self.stop {
            step("start")?;
        }
        Ok(())
    }
}

// The panel conveys the confirmed target and the identity seen by the user,
// never a file name, command line, script or credential.
#[derive(serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ticket {
    expected: SocketAddrV4,
    previous: Option<(u32, u64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    change_from: Option<SocketAddrV4>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) switch: Option<deployment::Switch>,
}

impl Ticket {
    pub(crate) fn start(saved: SocketAddrV4, expected: SocketAddrV4) -> Self {
        Self {
            expected,
            previous: None,
            change_from: (saved != expected).then_some(saved),
            switch: None,
        }
    }
    pub(crate) fn online(core: LocalCore, change: Option<Option<Ipv4Addr>>) -> Result<Self> {
        Ok(Self {
            expected: core.address(change.unwrap_or(core.lan))?,
            previous: Some((core.instance.pid, core.instance.created)),
            change_from: None,
            switch: None,
        })
    }

    fn execute(self, action: &str, root: PathBuf, env_path: PathBuf) -> Result<()> {
        let (mut op, client) = match (action, self.previous, self.change_from) {
            ("component.start", None, None) | ("component.listen", None, Some(_)) => {
                ensure!(
                    discover_at(&root).is_none(),
                    "内核已在运行 / Already online"
                );
                let expected = validate_listener(self.expected)?;
                let backup = self.start_backup(read_env(&env_path)?)?;
                (
                    Operation {
                        root,
                        env_path,
                        before: None,
                        expected,
                        backup,
                        live: vec![],
                        stop: false,
                        recovering: false,
                        applied: false,
                    },
                    None,
                )
            }
            ("component.restart" | "component.listen", Some((pid, created)), None) => {
                let c = Client::load()?.context("连接已失效 / Connection expired")?;
                let core = discover_at(&root).context("服务未运行 / Core offline")?;
                ensure!(
                    (core.instance.pid, core.instance.created) == (pid, created),
                    "服务已变化 / Core changed"
                );
                let ip = *self.expected.ip();
                let change = (action == "component.listen")
                    .then_some((ip != Ipv4Addr::LOCALHOST).then_some(ip));
                (
                    Operation::prepare_at(root, env_path, core, &c, change, false)?,
                    Some(c),
                )
            }
            _ => bail!("Unexpected service action"),
        };
        ensure!(
            op.expected == self.expected,
            "监听设置已变化 / Listener changed"
        );
        if let Some(plan) = self.switch {
            ensure!(
                action == "component.restart",
                "Switch requires an approved restart"
            );
            return op.switch_release(client.as_ref().context("Missing connection")?, plan);
        }
        op.execute(client.as_ref())
    }

    fn start_backup(&self, old: Option<String>) -> Result<Option<Backup>> {
        let text = old.as_deref().unwrap_or_default();
        let saved = saved_listener(text)?;
        ensure!(
            saved == self.change_from.unwrap_or(self.expected)
                && saved.port() == self.expected.port(),
            "监听已变化，请刷新 / Listener changed. Refresh first."
        );
        if self.change_from.is_none() {
            return Ok(None);
        }
        let next = updated(text, saved, self.expected)?;
        Ok(Some(Backup { old, next }))
    }
}

fn check_start_port(target: SocketAddrV4) -> Result<()> {
    let table = listeners().context("无法检查端口 / Cannot check port")?;
    ensure!(
        !sockets(&table)
            .context("无法检查端口 / Cannot check port")?
            .any(|(_, ip, port)| {
                port == target.port()
                    && (ip.is_unspecified() || ip == Ipv4Addr::LOCALHOST || ip == *target.ip())
            }),
        "端口被占用，未更改配置 / Port busy; configuration unchanged"
    );
    Ok(())
}

mod upgrade;

pub(crate) fn run_service() -> Result<bool> {
    Ok(crate::sdk::component::serve::<Ticket>(|frame| {
        paths()
            .and_then(|(root, path)| frame.request.execute(&frame.action, root, path))
            .map_err(|e| crate::clean(&e.to_string(), 400))
    })?)
}

#[cfg(test)]
mod tests;
