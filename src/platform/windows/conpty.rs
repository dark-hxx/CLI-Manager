//! alacritty_terminal 0.26 按文件名加载 conpty.dll。先用绝对路径加载并保留引用，
//! 让后续 PTY 复用同一模块，不把运行时目录加入应用或子进程的 PATH。
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::Path,
    ptr::null_mut,
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::FreeLibrary,
    Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ},
    System::LibraryLoader::{
        GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    },
};

const DLL: &str = "conpty.dll";
const HOST: &str = "OpenConsole.exe";

struct Bundle {
    directory: &'static str,
    dll: &'static [u8],
    host: &'static [u8],
}

macro_rules! bundle {
    ($arch:literal) => {
        Some(Bundle {
            directory: concat!("conpty-1.24.260512001-", $arch),
            dll: include_bytes!(concat!("../../../assets/conpty/", $arch, "/conpty.dll")),
            host: include_bytes!(concat!(
                "../../../assets/conpty/",
                $arch,
                "/OpenConsole.exe"
            )),
        })
    };
}
#[cfg(target_arch = "x86_64")]
const BUNDLE: Option<Bundle> = bundle!("x64");
#[cfg(target_arch = "aarch64")]
const BUNDLE: Option<Bundle> = bundle!("arm64");
#[cfg(target_arch = "x86")]
const BUNDLE: Option<Bundle> = bundle!("x86");
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "x86")))]
const BUNDLE: Option<Bundle> = None;

static ENABLED: OnceLock<bool> = OnceLock::new();
// 保留已校验文件的只读句柄。后续开标签时 DLL 还会按相邻路径启动 OpenConsole。
static RUNTIME: OnceLock<Option<[File; 3]>> = OnceLock::new();

pub(crate) fn configure(enabled: bool) {
    let _ = ENABLED.set(enabled);
}

pub(crate) enum Status {
    Ready,
    Restart,
    Fallback,
}

pub(crate) fn status(selected: bool) -> Status {
    if ENABLED.get().is_some_and(|&enabled| enabled != selected) {
        Status::Restart
    } else if selected && matches!(RUNTIME.get(), Some(None)) {
        Status::Fallback
    } else {
        Status::Ready
    }
}

// 在首个 PTY 的后台启动线程执行。并发恢复必须等同一次加载结束再调用 tty::new。
pub(crate) fn prepare() {
    if !ENABLED.get_or_init(|| true) {
        return;
    }
    RUNTIME.get_or_init(|| {
        #[cfg(not(test))]
        let root = crate::model::data_dir().ok()?;
        #[cfg(test)]
        let root = std::path::PathBuf::from(env!("OUT_DIR"));
        let bundle = BUNDLE?;
        match load(&root, &bundle) {
            Ok(guards) => Some(guards),
            Err(error) => {
                eprintln!("ConPTY: {error:#}. Using the default PTY backend.");
                None
            }
        }
    });
}

fn verified_file(dir: &Path, name: &str, bytes: &[u8]) -> Result<File> {
    let path = dir.join(name);
    if fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        // 同版本的多个实例可能同时首次启动，只有完整文件可以发布，绝不覆盖已有文件。
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(bytes)?;
        if let Err(error) = temp.into_temp_path().persist_noclobber(&path)
            && error.error.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(error.error.into());
        }
    }
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && !crate::files::is_link(&meta) && meta.len() == bytes.len() as u64,
        "invalid runtime file"
    );
    let mut buf = [0; 16384];
    for chunk in bytes.chunks(buf.len()) {
        file.read_exact(&mut buf[..chunk.len()])?;
        ensure!(&buf[..chunk.len()] == chunk, "runtime file mismatch");
    }
    Ok(file)
}

fn load(root: &Path, bundle: &Bundle) -> Result<[File; 3]> {
    let _root = crate::local_fs::lock_cli_directory(root)
        .map_err(|reason| anyhow::anyhow!("runtime root unavailable ({reason:?})"))?;
    let dir = root.join(bundle.directory);
    if let Err(error) = fs::create_dir(&dir)
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error.into());
    }
    let mut parents = crate::local_fs::lock_cli_publish_directory(&dir)
        .map_err(|reason| anyhow::anyhow!("runtime directory unavailable ({reason:?})"))?;
    let directory = parents
        .pop()
        .ok_or_else(|| anyhow::anyhow!("missing runtime directory"))?;
    let path = dir.join(DLL);
    let dll = verified_file(&dir, DLL, bundle.dll).context(DLL)?;
    let host = verified_file(&dir, HOST, bundle.host).context(HOST)?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: 路径为 NUL 结尾的本机绝对路径，两份文件均已与嵌入内容逐字节核对。
    // 限制依赖搜索范围。仅在失败时释放本次引用，成功时保留到进程退出。
    unsafe {
        let module = LoadLibraryExW(wide.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if module.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let exports = [
            c"CreatePseudoConsole",
            c"ResizePseudoConsole",
            c"ClosePseudoConsole",
        ];
        if GetModuleHandleW(windows_sys::w!("conpty.dll")) != module
            || exports
                .iter()
                .any(|name| GetProcAddress(module, name.as_ptr().cast()).is_none())
        {
            FreeLibrary(module);
            anyhow::bail!("unexpected ConPTY module or exports");
        }
    }
    Ok([directory, dll, host])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{Language, Tool},
        terminal::{Runtime, Session},
    };
    use alacritty_terminal::{
        grid::{Dimensions, Scroll},
        term::TermMode,
    };
    use serde_json::json;
    use std::time::{Duration, Instant};

    #[test]
    fn cache_reuses_verified_files_and_rejects_modified_peers() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let bytes = b"expected";
        for name in [DLL, HOST] {
            let guard = verified_file(dir, name, bytes)?;
            let second = verified_file(dir, name, bytes)?;
            assert!(fs::write(dir.join(name), b"tampered").is_err());
            drop((guard, second));
            fs::write(dir.join(name), b"tampered")?;
            assert!(verified_file(dir, name, bytes).is_err());
            assert_eq!(fs::read(dir.join(name))?, b"tampered");
        }
        Ok(())
    }

    #[test]
    fn concurrent_initialization_pins_the_bundled_runtime() {
        if BUNDLE.is_none() {
            return;
        }
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(prepare);
            }
        });
        assert!(RUNTIME.get().unwrap().is_some());
        assert!(matches!(status(true), Status::Ready));
        assert!(matches!(status(false), Status::Restart));
    }

    #[test]
    #[ignore = "requires local Codex, synthetic rollout and isolated Home, no model requests"]
    fn codex_resume_preserves_scrollback() -> Result<()> {
        resume_fixture(false)
    }

    #[test]
    #[ignore = "requires local Codex, synthetic managed profile, no model requests"]
    fn managed_project_resumes_old_codex_table_with_native_bearer() -> Result<()> {
        resume_fixture(true)
    }

    fn resume_fixture(managed: bool) -> Result<()> {
        let tmp = tempfile::tempdir_in(std::env::current_dir()?.join("target"))?;
        let cwd = tmp.path().join("project");
        let home = tmp.path().join(".codex");
        let sessions = home.join("sessions/2026/01/10");
        fs::create_dir(&cwd)?;
        fs::create_dir_all(&sessions)?;
        let default_provider = if managed { "other" } else { "fixture" };
        let native_token = if managed {
            "experimental_bearer_token='synthetic-native'"
        } else {
            ""
        };
        fs::write(
            home.join("config.toml"),
            format!(
                "check_for_update_on_startup=false\nmodel_provider='{default_provider}'\nmodel='gpt-5.4'\n\
             [model_providers.other]\nname='other'\nbase_url='http://127.0.0.1:8/v1'\nwire_api='responses'\n\
             [model_providers.fixture]\nname='fixture'\nbase_url='http://127.0.0.1:9/v1'\n\
             wire_api='responses'\n{native_token}\n[projects.'{}']\ntrust_level='trusted'\n",
                cwd.display()
            ),
        )?;
        let id = uuid::Uuid::new_v4();
        let time = "2026-01-10T10:00:00.000Z";
        let mut rollout =
            File::create(sessions.join(format!("rollout-2026-01-10T10-00-00-{id}.jsonl")))?;
        let body = (0..180)
            .map(|i| format!("Scrollback row {i:03}\n"))
            .collect::<String>();
        for event in [
            json!({"timestamp":time,"type":"session_meta","payload":{"id":id.to_string(),
                "cwd":cwd,"timestamp":time,"originator":"codex_cli_rs","cli_version":"0.180.0",
                "source":"cli","model_provider":"fixture"}}),
            json!({"timestamp":time,"type":"event_msg","payload":{"type":"user_message",
                "message":"Show rows","images":[],"local_images":[]}}),
            json!({"timestamp":time,"type":"response_item","payload":{"type":"message","role":"assistant",
                "content":[{"type":"output_text","text":body}]}}),
            json!({"timestamp":time,"type":"event_msg","payload":{"type":"agent_message","message":body}}),
        ] {
            writeln!(rollout, "{event}")?;
        }
        drop(rollout);
        let provider = if managed {
            use crate::model::{Provider, Settings};
            use crate::provider::{KeyAction, LaunchProvider, Managed};
            let mut prefs = Settings::default();
            let item = Provider {
                id: 1,
                tool: Tool::Codex,
                name: "Local test".into(),
                target: String::new(),
                managed: Some(Managed {
                    model: "gpt-5.4".into(),
                    base_url: "http://127.0.0.1:9/v1".into(),
                    document: "[model_providers.new_table]\nname='Test'".into(),
                    ..Managed::new(Tool::Codex)
                }),
            };
            prefs.providers.push(item);
            prefs
                .change_key(
                    1,
                    KeyAction::Save {
                        id: None,
                        label: "Fixture",
                        secret: "synthetic-profile",
                    },
                )
                .map_err(anyhow::Error::msg)?;
            Some(LaunchProvider::capture(&prefs.providers[0], &prefs))
        } else {
            None
        };
        let runtime = Runtime {
            home: Some(tmp.path().to_owned()),
            lang: Language::English,
            wsl: false,
            cmd_init: false,
            custom_shell: None,
            agent_key: None,
            connections: Default::default(),
            history: 1000,
            status: None,
        };
        let (session, _) = Session::spawn_project(
            &cwd,
            Tool::Codex,
            provider,
            &format!("--no-daemon resume {id}"),
            "",
            runtime,
        )?;
        let deadline = Instant::now() + Duration::from_secs(16);
        while !session.done() && !session.text().contains("row 179") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let history = session.term.lock().history_size();
        eprintln!("history={history}, mode={:?}", session.mode());
        assert!(!session.done() && !session.mode().contains(TermMode::ALT_SCREEN));
        let output = session.text();
        assert!(history > 100);
        let rows: Vec<_> = output
            .lines()
            .filter_map(|line| line.split_once("Scrollback row ").map(|(_, n)| n.trim()))
            .collect();
        assert_eq!(rows.len(), 180);
        for (index, line) in rows.into_iter().enumerate() {
            assert_eq!(line, format!("{index:03}"));
        }
        session.scroll(Scroll::Top);
        assert!(session.term.lock().grid().display_offset() > 100);
        session.scroll(Scroll::Bottom);
        assert_eq!(session.term.lock().grid().display_offset(), 0);
        Ok(())
    }
}
