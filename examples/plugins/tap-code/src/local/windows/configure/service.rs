//! Service policy lives in the plugin; the desktop only invokes this same package.
use super::super::deployment::{
    self,
    tools::{checked_command, powershell},
};
use super::*;

// This exact local build was verified alongside 656. Allow service operations
// only; it is NOT added to the device-token or provider-import allowlist.
const LOCAL_BUILD: &str = "pre-0.0.4-fardock.308cf6c";
const LOCAL_IMAGE: &str = "2a7865265d1a7fde92a579e11f5325974dabeec860fa694655e73fe0207b27b9";

pub(super) fn image(path: &Path) -> Result<File> {
    let version = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str());
    let file = match version {
        Some(deployment::CURRENT) => tested_image(path),
        Some(LOCAL_BUILD) => verified_image(path, &[LOCAL_IMAGE]),
        _ => None,
    }
    .context("内核版本未经核验 / Unverified local Core")?;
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
            matches!(version.trim(), deployment::CURRENT | LOCAL_BUILD),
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
            frozen(&record, 8192)?;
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
}

impl Ticket {
    pub(crate) fn start(expected: SocketAddrV4) -> Self {
        Self {
            expected,
            previous: None,
        }
    }
    pub(crate) fn online(core: LocalCore, change: Option<Option<Ipv4Addr>>) -> Result<Self> {
        Ok(Self {
            expected: core.address(change.unwrap_or(core.lan))?,
            previous: Some((core.instance.pid, core.instance.created)),
        })
    }

    fn execute(self, action: &str, root: PathBuf, env_path: PathBuf) -> Result<()> {
        let (mut op, client) = match (action, self.previous) {
            ("component.start", None) => {
                ensure!(
                    discover_at(&root).is_none(),
                    "内核已在运行 / Already online"
                );
                let expected =
                    validate_listener(configured(&read_env(&env_path)?.unwrap_or_default())?)?;
                (
                    Operation {
                        root,
                        env_path,
                        before: None,
                        expected,
                        backup: None,
                        live: vec![],
                        stop: false,
                        recovering: false,
                        applied: false,
                    },
                    None,
                )
            }
            ("component.restart" | "component.listen", Some((pid, created))) => {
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
        op.execute(client.as_ref())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    action: String,
    request: Ticket,
}

fn dispatch(input: impl Read, resolve: impl FnOnce() -> Result<(PathBuf, PathBuf)>) -> Result<()> {
    let mut data = Vec::new();
    input.take(1025).read_to_end(&mut data)?;
    ensure!(data.len() <= 1024, "Invalid service request");
    let Frame { action, request } =
        serde_json::from_slice(&data).context("Invalid component ticket")?;
    let (root, path) = resolve()?;
    request.execute(&action, root, path)
}

pub(crate) fn run_service() -> Result<()> {
    let result = dispatch(std::io::stdin().lock(), paths);
    let error = result.err().map(|e| crate::clean(&e.to_string(), 400));
    serde_json::to_writer(
        std::io::stdout().lock(),
        &serde_json::json!({"error":error}),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
