use anyhow::{Context, Result, bail, ensure};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
pub(crate) fn powershell(local: &Path, roaming: &Path) -> Result<Command> {
    let system =
        PathBuf::from(std::env::var_os("SystemRoot").context("No SystemRoot")?).join("System32");
    let mut cmd = Command::new(system.join("WindowsPowerShell/v1.0/powershell.exe"));
    cmd.env_clear();
    // The plugin environment intentionally omits real home and user credentials.
    cmd.env("SystemRoot", system.parent().context("Invalid SystemRoot")?)
        .env("WINDIR", system.parent().context("Invalid SystemRoot")?)
        .env("PATH", &system)
        .env("TEMP", local)
        .env("TMP", local);
    cmd.env("LOCALAPPDATA", local)
        .env("APPDATA", roaming)
        .args([
            "-NoLogo",
            "-NonInteractive",
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

pub(crate) fn checked_command(mut cmd: Command, step: &str) -> Result<()> {
    let mut child = cmd
        .spawn()
        .context("无法运行已核验的管理脚本 / Cannot run component manager")?;
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "管理脚本失败 / Component {step}: {status}"
            );
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("管理脚本超时 / Component {step} timed out")
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}
