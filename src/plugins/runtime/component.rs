//! Per-click independent entry of the *same* verified package. No shell, target
//! path, CLI arguments, environment overrides or callbacks supplied by the plugin.
use super::*;
use anyhow::bail;
use std::os::windows::process::CommandExt;
use windows_sys::Win32::System::{
    JobObjects::{
        IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        QueryInformationJobObject,
    },
    Threading::{CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, GetCurrentProcess},
};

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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Outcome {
    error: Value,
}

fn frame(action: &str, reply: Value) -> Result<Vec<u8>> {
    ensure!(
        matches!(
            action,
            "component.start" | "component.restart" | "component.listen"
        ) && reply["service"] == "componentV2"
            && reply.as_object().is_some_and(|o| o.len() == 2)
            && reply["request"].is_object(),
        "Unexpected component request"
    );
    let data = serde_json::to_vec(&json!({"action":action,"request":reply["request"]}))?;
    ensure!(data.len() <= 1024, "Component request too large");
    Ok(data)
}

pub(in crate::plugins) fn run(
    exe: &Path,
    storage: &Path,
    action: &str,
    reply: Value,
) -> Result<()> {
    let bytes = frame(action, reply)?;
    let mut cmd = Process::command(exe, storage)?;
    // A service needs the user's normal Windows paths, not the sidecar's fake HOME.
    // Never forward CLI credentials, proxies or all inherited variables.
    cmd.env_remove("HOME");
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
    let mut child = cmd
        .arg("--clim-component-v2")
        .creation_flags(manager_flags()?)
        .spawn()
        .context("无法运行独立服务入口 / Cannot start plugin service entry")?;
    let result = (|| -> Result<()> {
        child
            .stdin
            .take()
            .context("Missing input")?
            .write_all(&bytes)?;
        let reader = child.stdout.take().context("Missing output")?;
        let (tx, rx) = sync_channel(1);
        thread::Builder::new()
            .name("component-result".into())
            .spawn(move || {
                let mut buf = Vec::new();
                let _ = tx.send(reader.take(1025).read_to_end(&mut buf).map(|_| buf));
            })?;
        let deadline = Instant::now() + Duration::from_secs(155);
        loop {
            if let Some(status) = child.try_wait()? {
                ensure!(
                    status.success(),
                    "服务入口失败，请重新检测 / Service entry failed"
                );
                break;
            }
            ensure!(
                Instant::now() < deadline,
                "服务操作超时，请重新检测 / Service timed out"
            );
            thread::sleep(Duration::from_millis(100));
        }
        let out = rx.recv_timeout(Duration::from_secs(1))??;
        ensure!(out.len() <= 1024, "Component response too large");
        match serde_json::from_slice::<Outcome>(&out)?.error {
            Value::Null => Ok(()),
            Value::String(msg)
                if !msg.is_empty() && msg.len() <= 512 && !msg.chars().any(char::is_control) =>
            {
                bail!("{msg}")
            }
            _ => bail!("Invalid service response"),
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[test]
fn only_a_bounded_service_frame_can_use_the_fixed_entry() {
    let request = json!({"service":"componentV2","request":{"port":42}});
    assert!(frame("component.start", request.clone()).is_ok());
    for action in [
        "component.install",
        "component.stop",
        "workspace.sync",
        "other",
    ] {
        assert!(frame(action, request.clone()).is_err());
    }
    for bad in [
        json!({"service":"managed"}),
        json!({"service":"componentV2","request":{},"command":"x"}),
        json!({"service":"componentV2","request":{"x":"a".repeat(1100)}}),
    ] {
        assert!(frame("component.restart", bad).is_err());
    }
}
