//! Windows user-installed component policy. No plugin-supplied scripts,
//! arguments, environment, paths or task registration. Never relax the sidecar Job.
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
    System::JobObjects::{
        IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        QueryInformationJobObject,
    },
    System::Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, GetCurrentProcess},
};

// Service launch and credential delivery retain independent checks until their own migration.
const TRUSTED_SERVICE: &str = "pre-0.0.4";
const SCRIPT: &str = "58254b56debfda4df32c8c58239e4ccd602df4107f983015625f20acf203976a";
pub(crate) const IMAGE: &str = "c1a83a933f39f16b0438f51d18123911983a1de12efa00cdb15a534403bfcc01";

fn locked(path: &Path, max: u64) -> Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.len() <= max
            && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Invalid component file"
    );
    Ok(file)
}

fn directory(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Invalid component directory"
    );
    Ok(())
}

pub(crate) fn verify_profile_root(root: &Path) -> Result<PathBuf> {
    let release_dir = root.join("releases").join(TRUSTED_SERVICE);
    for dir in [
        root,
        &root.join("data"),
        &root.join("releases"),
        &release_dir,
    ] {
        directory(dir)?;
    }
    let record: serde_json::Value =
        serde_json::from_reader(locked(&root.join(".tap-code-managed"), 4096)?)?;
    let mut version = String::new();
    locked(&root.join("current.txt"), 120)?.read_to_string(&mut version)?;
    ensure!(
        record["managedBy"] == "tap-code"
            && record["instance"] == "tap-code"
            && record["installDir"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&root.to_string_lossy()))
            && version.trim() == TRUSTED_SERVICE,
        "版本校验失败 / Unverified component version"
    );
    Ok(release_dir.join("tap-code-server.exe"))
}

fn manager_flags() -> Result<u32> {
    let mut job = 0;
    // A service inherited from an enclosing Job can die with the host or lose its Holder.
    // SAFETY: pseudo-handle is valid for the current process; job points to a BOOL.
    ensure!(
        unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &mut job) } != 0,
        "无法检查宿主进程 / Cannot verify host Job"
    );
    if job == 0 {
        return Ok(CREATE_NO_WINDOW);
    }
    // This is the desktop's enclosing job, never the restricted plugin job.
    // Only use independent startup when the owner explicitly permits it.
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: null identifies the current Job, buffer and size match the requested class.
    let ok = unsafe {
        QueryInformationJobObject(
            std::ptr::null_mut(),
            JobObjectExtendedLimitInformation,
            (&mut info as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
            std::ptr::null_mut(),
        )
    };
    let flags = info.BasicLimitInformation.LimitFlags;
    ensure!(
        ok != 0
            && flags & (JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK) != 0,
        "请从资源管理器独立启动桌面端后重试 / Launch the app outside a Windows Job"
    );
    Ok(if flags & JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK != 0 {
        CREATE_NO_WINDOW
    } else {
        CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB
    })
}

pub(crate) fn execute(action: &str, report: &dyn Fn(&'static str)) -> Result<()> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("No LOCALAPPDATA")?);
    let roaming = PathBuf::from(std::env::var_os("APPDATA").context("No APPDATA")?);
    run(action, &local, &roaming, "tap-code", report)
}

fn run(
    action: &str,
    local: &Path,
    roaming: &Path,
    instance: &str,
    report: &dyn Fn(&'static str),
) -> Result<()> {
    let steps: &[&str] = match action {
        "component.restart" | "component.listen" => &["stop", "start"],
        "component.start" => &["start"],
        "component.stop" => &["stop"],
        _ => bail!("Unsupported component operation"),
    };
    let root = local.join(instance);
    let release = root.join("releases").join(TRUSTED_SERVICE);
    for dir in [
        &root,
        &root.join("releases"),
        &release,
        &root.join("data"),
        &roaming.join(instance),
    ] {
        directory(dir)?;
    }
    let _marker = locked(&root.join(".tap-code-managed"), 4096)?;
    let mut current = locked(&root.join("current.txt"), 120)?;
    let mut version = String::new();
    current.read_to_string(&mut version)?;
    let script = release.join("tap-code.ps1");
    let mut file = locked(&script, 256 * 1024)?;
    let mut source = String::new();
    file.read_to_string(&mut source)?;
    let digest = Sha256::digest(
        source
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .as_bytes(),
    );
    let mut image = locked(&release.join("tap-code-server.exe"), 128 << 20)?;
    let mut sum = Sha256::new();
    std::io::copy(&mut image, &mut sum)?;
    ensure!(
        version.trim() == TRUSTED_SERVICE
            && format!("{digest:x}") == SCRIPT
            && format!("{:x}", sum.finalize()) == IMAGE,
        "版本校验失败 / Unverified component version"
    );
    for step in steps {
        report(step);
        let mut cmd = powershell(local, roaming)?;
        cmd.arg("-File")
            .arg(&script)
            .args(["--name", instance, *step])
            .current_dir(root.join("data"))
            .creation_flags(manager_flags()?);
        checked_command(cmd, step)?;
    }
    Ok(())
}

fn powershell(local: &Path, roaming: &Path) -> Result<Command> {
    let system =
        PathBuf::from(std::env::var_os("SystemRoot").context("No SystemRoot")?).join("System32");
    let mut cmd = Command::new(system.join("WindowsPowerShell/v1.0/powershell.exe"));
    cmd.env_clear();
    for key in [
        "SystemRoot",
        "WINDIR",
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
        "PUBLIC",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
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

fn checked_command(mut cmd: Command, step: &str) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "isolated component fixture only"]
    fn managed_fixture() -> Result<()> {
        let root = PathBuf::from(std::env::var("CLIM_FIXTURE_ROOT")?);
        ensure!(
            root.is_absolute() && !root.is_symlink(),
            "Invalid test root"
        );
        let instance = std::env::var("CLIM_FIXTURE_INSTANCE")?;
        ensure!(
            root.file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with("tap-eval-"))
                && instance.starts_with("tapqa-")
                && instance[6..].bytes().all(|c| c.is_ascii_hexdigit()),
            "invalid fixture"
        );
        run(
            &std::env::var("CLIM_FIXTURE_ACTION")?,
            &root.join("local"),
            &root.join("roaming"),
            &instance,
            &|_| {},
        )
    }
    #[test]
    fn reject_unknown_operations_and_mismatched_binaries() {
        let temp = tempfile::tempdir().unwrap();
        let p = temp.path();
        assert!(run("custom", p, p, "fixture", &|_| {}).is_err());
        let root = p.join("fixture");
        let release = root.join("releases/pre-0.0.4");
        std::fs::create_dir_all(&release).unwrap();
        std::fs::create_dir(root.join("data")).unwrap();
        for file in [
            "current.txt",
            ".tap-code-managed",
            "releases/pre-0.0.4/tap-code.ps1",
            "releases/pre-0.0.4/tap-code-server.exe",
        ] {
            std::fs::write(root.join(file), "pre-0.0.4").unwrap();
        }
        assert!(
            run("component.restart", p, p, "fixture", &|_| {})
                .unwrap_err()
                .to_string()
                .contains("Unverified")
        );
    }
}
