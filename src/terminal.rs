use crate::model::{Language, Tool};
use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::{Dimensions, Scroll},
    index::{Boundary, Column, Direction, Line, Point, Side},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::{Config, Osc52, TermMode, search::RegexSearch},
    tty,
    vte::ansi::{CursorShape, CursorStyle, Rgb},
};
use anyhow::{Context as _, Result, ensure};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
};

mod backend;
use backend::Backend;
mod edit;
mod launcher;
mod mouse;
pub(crate) use mouse::Mouse;
mod options;
pub(crate) mod startup;
#[cfg(windows)]
mod windows_pty;
use crate::platform::shell;
pub(crate) use launcher::validate_target;
pub(crate) use options::{parse_env, reserved as reserved_env, safe_argument, validate_launch};
#[cfg(not(target_os = "macos"))]
pub(crate) use shell::system_program;
pub(crate) use shell::{available_shells, check_shell_file, valid_shell_path};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}

impl Size {
    pub const INITIAL: Self = Self {
        cols: 96,
        rows: 28,
        width: 8,
        height: 21,
    };
    fn window(self) -> WindowSize {
        WindowSize {
            num_lines: self.rows,
            num_cols: self.cols,
            cell_width: self.width,
            cell_height: self.height,
        }
    }
}
impl Dimensions for Size {
    fn columns(&self) -> usize {
        self.cols as usize
    }
    fn screen_lines(&self) -> usize {
        self.rows as usize
    }
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
}

const ANSI: [u32; 16] = [
    0x19212e, 0xff838c, 0x83dfaa, 0xffd38b, 0x83b6ff, 0xca9cfe, 0x61d8d4, 0xdce4ed, 0x758298,
    0xffa1aa, 0xa3edbc, 0xffe4a7, 0xa3caff, 0xdab8ff, 0x90ece2, 0xffffff,
];
pub const BG: u32 = 0x282c34;
pub const FG: u32 = 0xe2e2e5;
pub fn indexed(n: usize) -> u32 {
    match n {
        0..16 => ANSI[n],
        16..232 => {
            let id = n - 16;
            let c = |i: usize| [0u32, 95, 135, 175, 215, 255][i % 6];
            c(id / 36) << 16 | c(id / 6) << 8 | c(id)
        }
        232..256 => (8 + (n as u32 - 232) * 10) * 0x010101,
        256 | 267 => FG,
        257 | 268 => BG,
        258 => 0x5ce0c4,
        259..267 => ANSI[n - 259],
        _ => FG,
    }
}

struct Signals {
    pulse: async_channel::Sender<()>,
    sender: OnceLock<Backend>,
    size: std::sync::Mutex<WindowSize>,
    exited: AtomicBool,
    exit_code: AtomicI64,
}

impl Signals {
    fn input(&self, bytes: Vec<u8>) -> bool {
        !bytes.is_empty()
            && !self.exited.load(Ordering::Acquire)
            && self.sender.get().is_some_and(|tx| tx.input(bytes))
    }
    fn reply(&self, text: String) {
        self.input(text.into_bytes());
    }
    fn wake(&self) {
        // 队列只合并“需要重绘”通知，字节流由 PTY 线程按序直接解析到网格中。
        let _ = self.pulse.try_send(());
    }
}

#[derive(Clone)]
pub struct Bridge(Arc<Signals>);
impl EventListener for Bridge {
    fn send_event(&self, event: Event) {
        let s = &self.0;
        match event {
            Event::PtyWrite(text) => s.reply(text),
            Event::TextAreaSizeRequest(format) => {
                if let Ok(size) = s.size.lock() {
                    s.reply(format(*size));
                }
            }
            Event::ColorRequest(index, format) => {
                let n = indexed(index);
                s.reply(format(Rgb {
                    r: (n >> 16) as u8,
                    g: (n >> 8) as u8,
                    b: n as u8,
                }));
            }
            Event::ChildExit(status) => {
                if let Some(code) = status.code() {
                    s.exit_code.store(code as i64, Ordering::Release);
                }
            }
            Event::Exit => {
                s.exited.store(true, Ordering::Release);
                s.wake();
            }
            Event::Wakeup => s.wake(),
            _ => {}
        }
    }
}

pub struct Session {
    edit: std::cell::RefCell<edit::Input>,
    pointer: mouse::Pointer,
    pub(crate) codex_profile: Option<std::path::PathBuf>,
    /// 会话在发行版内运行时的位置，发行版已写明。
    pub(crate) wsl: Option<crate::wsl::Place>,
    pub(crate) id: uuid::Uuid,
    pub(crate) started: std::time::Instant,
    root: Option<u32>,
    pub(crate) cwd: std::path::PathBuf,
    pub term: Arc<FairMutex<Term<Bridge>>>,
    signals: Arc<Signals>,
    pub size: Size,
}

pub struct Runtime {
    /// 项目在 WSL 中运行时，CLI 也在同一发行版内启动。
    pub wsl: bool,
    pub cmd_init: bool,
    pub agent_key: Option<String>,
    pub home: Option<std::path::PathBuf>,
    pub lang: Language,
    pub custom_shell: Option<std::path::PathBuf>,
    pub connections: crate::connections::Connections,
    pub history: usize,
    pub status: Option<String>,
}

fn isolate_codex(args: &mut Vec<String>) {
    if !args.iter().take_while(|s| *s != "--").any(|arg| {
        matches!(arg.as_str(), "--no-daemon" | "--remote") || arg.starts_with("--remote=")
    }) {
        args.insert(0, "--no-daemon".into());
    }
}

impl Runtime {
    fn configure(
        &self,
        tool: Tool,
        args: &mut Vec<String>,
        env: &mut HashMap<String, String>,
        wsl_home: Option<Option<&str>>,
    ) -> Result<()> {
        if let Some(home) = wsl_home {
            if let Some(home) = home {
                crate::model::cli_home::apply_wsl_home(tool, home, env, self.lang)?;
            }
            self.connections.apply_wsl(tool, env)?;
        } else {
            if let Some(home) = &self.home {
                crate::model::cli_home::apply_home(tool, home, env, self.lang)?;
            }
            self.connections.apply(tool, env)?;
        }
        // 共享服务会沿用首个进程的 Hook 通道，导致后开的标签串会话或回调过期。
        if tool == Tool::Codex && self.agent_key.is_some() {
            isolate_codex(args);
        }
        // Codex 的全屏界面自行消费滚轮，宿主没有可寻址的回滚行。
        // 只调整本次直启的 argv，不改 CLI Home、项目参数或用户输入。
        if tool == Tool::Codex
            && !args
                .iter()
                .take_while(|s| *s != "--")
                .any(|arg| arg == "--no-alt-screen" || arg.contains("tui.alternate_screen"))
        {
            args.insert(0, "--no-alt-screen".into());
        }
        if tool == Tool::Codex
            && let Some(status) = &self.status
        {
            ensure!(
                !args
                    .iter()
                    .any(|arg| arg.contains("tui.status_line") || arg.starts_with("tui=")),
                "重复配置 Codex 状态行 / Duplicate Codex status line"
            );
            ensure!(options::safe_argument(status), "Invalid status line");
            args.splice(0..0, ["-c".to_string(), status.clone()]);
        }
        Ok(())
    }
}

fn apply_path(project: Option<String>, env: &mut HashMap<String, String>) {
    let Some(project) = project else {
        return;
    };
    let host = env.remove("PATH").unwrap_or_else(|| {
        std::env::var_os("PATH")
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    env.insert("PATH".into(), options::merge_path(&project, &host));
}

impl Session {
    // 调用方在后台执行；项目、程序和供应商文件的磁盘检查都不能在渲染线程进行。
    pub fn spawn_project(
        path: &Path,
        tool: Tool,
        provider: Option<crate::provider::LaunchProvider>,
        args: &str,
        env: &str,
        runtime: Runtime,
    ) -> Result<(Self, async_channel::Receiver<()>)> {
        let place = Self::wsl_place(path, tool, &runtime)?;
        let mut args = options::parse_args(args, runtime.lang).map_err(anyhow::Error::msg)?;
        let mut provider = provider;
        if tool == Tool::Codex
            && place.is_none()
            && let Some(plan) = provider.as_mut()
            && plan.managed_codex()
        {
            plan.project_resume(&args, path, env, runtime.home.as_deref())?;
            // 即使关闭 Hook，供应商密钥也必须由本次进程的环境提供。
            isolate_codex(&mut args);
        }
        let mut env = options::parse_env(env, runtime.lang).map_err(anyhow::Error::msg)?;
        // 先取出，免得经 WSLENV 覆盖 Linux PATH，或被 macOS 的程序搜索路径替换。
        let project_path = options::take_path(&mut env);
        if matches!(tool, Tool::CustomShell(_)) {
            ensure!(
                provider.is_none() && args.is_empty(),
                "Unexpected shell arguments"
            );
            let Some(program) = runtime.custom_shell.as_deref() else {
                anyhow::bail!(runtime.lang.t("未找到 Shell 配置", "Missing shell profile"))
            };
            let shell = shell::custom_shell(path, program, runtime.lang, &mut env)?;
            apply_path(project_path, &mut env);
            return Self::start_with_snapshot(path, shell, env, None, runtime.history, false);
        }
        // Finder does not load the interactive PATH. Resolve before unlocking
        // credentials or publishing a profile for a CLI that isn't installed.
        #[cfg(target_os = "macos")]
        let resolved = shell::resolve_program(path, tool, &mut env)?;
        let (mut plan, relay) = provider
            .map(|p| {
                p.prepare_for_pty(
                    tool,
                    &mut args,
                    &mut env,
                    place.is_none(),
                    &runtime.connections,
                )
            })
            .transpose()?
            .unwrap_or_default();
        if let Some(place) = &place {
            let home =
                crate::model::cli_home::wsl_home(runtime.home.as_deref(), place, runtime.lang)?;
            runtime.configure(tool, &mut args, &mut env, Some(home.as_deref()))?;
            plan.materialize_wsl(home.as_deref(), place, runtime.lang)?;
        } else {
            runtime.configure(tool, &mut args, &mut env, None)?;
            if relay.is_some() {
                crate::provider::relay::bypass_loopback(&mut env);
            }
            plan.materialize(runtime.home.as_deref(), path, runtime.lang)?;
        }
        if tool == Tool::Claude
            && let Some(layout) = runtime.status.as_deref()
        {
            crate::settings::statusline::prepare(
                layout,
                &args,
                &mut plan.target,
                &mut plan.snapshot,
                place.as_ref(),
            )?;
        }
        if let (Tool::Claude, Some(place), Some(target)) = (tool, &place, &mut plan.target) {
            ensure!(
                Path::new(target).is_file(),
                "Claude Code settings file not found"
            );
            *target = place
                .translate(Path::new(target))
                .context("Claude Code settings are not visible in WSL")?;
        }
        if let Some(channel) = runtime.agent_key
            && Tool::CLIS.contains(&tool)
        {
            let key = crate::subagents::bridge::KEY;
            #[cfg(windows)]
            {
                let wsl = env
                    .entry("WSLENV".into())
                    .or_insert_with(|| std::env::var("WSLENV").unwrap_or_default());
                if !wsl.split(':').any(|v| v.split('/').next() == Some(key)) {
                    if !wsl.is_empty() {
                        wsl.push(':');
                    }
                    wsl.push_str(key);
                }
                if tool == Tool::Agy {
                    // WSL supplies this value, never the Windows host.
                    let mut entries = wsl
                        .split(':')
                        .filter(|entry| entry.split('/').next() != Some("WSL_DISTRO_NAME"))
                        .collect::<Vec<_>>();
                    entries.push("WSL_DISTRO_NAME/w");
                    *wsl = entries.join(":");
                }
            }
            env.insert(key.into(), channel);
        } else if Tool::CLIS.contains(&tool) {
            // A disabled or failed managed bridge must not fall back to the external relay.
            env.insert(crate::subagents::bridge::KEY.into(), "disabled".into());
        }
        // 和原版一致，配置启动命令的 CMD 允许 AutoRun 初始化 Conda 等环境。
        // 空白终端继续用 /D；命令正文不拼到进程参数。
        let program = match &place {
            #[cfg(not(target_os = "macos"))]
            Some(place) if tool == Tool::Wsl => {
                ensure!(args.is_empty(), "Unexpected shell arguments");
                shell::wsl_shell(place, &mut env)
            }
            #[cfg(not(target_os = "macos"))]
            Some(place) => shell::wsl_cli(place, tool, plan.target.as_deref(), &args, &mut env)?,
            _ => shell::project_shell(
                #[cfg(not(target_os = "macos"))]
                path,
                #[cfg(target_os = "macos")]
                &resolved,
                tool,
                plan.target.as_deref(),
                &args,
                &mut env,
                runtime.cmd_init,
            )?,
        };
        apply_path(project_path, &mut env);
        let profile = plan
            .target
            .as_ref()
            .filter(|_| tool == Tool::Codex && place.is_none())
            .and_then(|name| {
                crate::model::cli_home::config_dir(tool, runtime.home.as_deref())
                    .map(|dir| dir.join(format!("{name}.config.toml")))
            });
        let (mut session, notices) = Self::start_with_resources(
            path,
            program,
            env,
            plan.snapshot,
            relay,
            runtime.history,
            place.as_ref().is_some_and(|p| p.distro.is_some()),
        )?;
        session.codex_profile = profile;
        session.wsl = place.map(|place| crate::wsl::Place {
            distro: place.distro.or_else(crate::wsl::default_distro),
            ..place
        });
        Ok((session, notices))
    }

    // UNC 目录的元数据不可靠，在发行版内确认；其余路径沿用宿主检查。
    fn wsl_place(path: &Path, tool: Tool, runtime: &Runtime) -> Result<Option<crate::wsl::Place>> {
        let place = (cfg!(windows)
            && (tool == Tool::Wsl || runtime.wsl && Tool::CLIS.contains(&tool)))
        .then(|| {
            crate::wsl::Place::for_launch(path).context(runtime.lang.t(
                "无法定位 WSL 项目目录，请检查发行版和盘符挂载。",
                "WSL project directory unavailable. Check the distribution and drive mounts.",
            ))
        })
        .transpose()?;
        if let Some(place) = place.as_ref().filter(|p| p.distro.is_some()) {
            let found = place.has_directory().context(runtime.lang.t(
                "WSL 未响应或发行版不可用",
                "WSL is not responding or the distribution is unavailable",
            ))?;
            ensure!(
                found,
                runtime.lang.t(
                    "WSL 发行版内没有此项目目录",
                    "Project directory not found in the WSL distribution"
                )
            );
        } else {
            ensure!(
                path.is_absolute() && path.is_dir(),
                "Project directory unavailable"
            );
        }
        Ok(place)
    }

    #[cfg(all(test, windows))]
    fn start(
        path: &Path,
        program: tty::Shell,
        env: HashMap<String, String>,
    ) -> Result<(Self, async_channel::Receiver<()>)> {
        Self::start_with_snapshot(path, program, env, None, 6000, false)
    }

    fn start_with_snapshot(
        path: &Path,
        program: tty::Shell,
        env: HashMap<String, String>,
        snapshot: Option<tempfile::NamedTempFile>,
        history: usize,
        inside_wsl: bool,
    ) -> Result<(Self, async_channel::Receiver<()>)> {
        Self::start_with_resources(path, program, env, snapshot, None, history, inside_wsl)
    }

    fn start_with_resources(
        path: &Path,
        program: tty::Shell,
        mut env: HashMap<String, String>,
        snapshot: Option<tempfile::NamedTempFile>,
        relay: Option<crate::provider::relay::Lease>,
        history: usize,
        inside_wsl: bool,
    ) -> Result<(Self, async_channel::Receiver<()>)> {
        // 快照已写完。启动前关闭写句柄，否则 Windows 下 Hook 的只读检查会遇到共享冲突。
        // 仅把清理路径交给 PTY 退出线程，启动失败时也会自动清理。
        let snapshot = snapshot.map(tempfile::NamedTempFile::into_temp_path);
        env.extend(
            [
                ("TERM", "xterm-256color"),
                ("COLORTERM", "truecolor"),
                ("TERM_PROGRAM", "CLI-Manager"),
                #[cfg(windows)]
                ("NoDefaultCurrentDirectoryInExePath", "1"),
            ]
            .map(|(k, v)| (k.to_string(), v.to_string())),
        );
        let mut options = tty::Options {
            shell: Some(program),
            // 发行版目录由 wsl.exe --cd 指定，宿主进程不以 UNC 为工作目录。
            working_directory: (!inside_wsl).then(|| path.to_path_buf()),
            env,
            drain_on_exit: true,
            ..Default::default()
        };
        let size = Size::INITIAL;
        #[cfg(windows)]
        crate::platform::conpty::prepare();
        let result = tty::new(&options, size.window(), 0);
        for value in options.env.values_mut() {
            zeroize::Zeroize::zeroize(value);
        }
        let pty = result?;
        #[cfg(windows)]
        let root = pty.child_watcher().pid().map(std::num::NonZeroU32::get);
        #[cfg(not(windows))]
        let root = Some(pty.child().id());
        #[cfg(windows)]
        let pty = windows_pty::WindowsPty::new(pty);
        let (mut session, notices) = Self::grid(path, history);
        session.root = root;
        let listener = Bridge(session.signals.clone());
        let event_loop = EventLoop::new(
            session.term.clone(),
            listener,
            pty,
            options.drain_on_exit,
            false,
        )?;
        let _ = session
            .signals
            .sender
            .set(Backend::Local(event_loop.channel()));
        let reader = event_loop.spawn();
        let end = session.signals.clone();
        // 不能在 GPUI 线程等待 ConPTY 关闭。
        std::thread::spawn(move || {
            let _ = reader.join();
            drop(relay);
            drop(snapshot);
            end.exited.store(true, Ordering::Release);
            end.wake();
        });
        Ok((session, notices))
    }

    fn grid(path: &Path, history: usize) -> (Self, async_channel::Receiver<()>) {
        let size = Size::INITIAL;
        let (pulse, notices) = async_channel::bounded(1);
        let signals = Arc::new(Signals {
            pulse,
            sender: OnceLock::new(),
            size: std::sync::Mutex::new(size.window()),
            exited: AtomicBool::new(false),
            exit_code: AtomicI64::new(i64::MIN),
        });
        let listener = Bridge(signals.clone());
        let config = Config {
            default_cursor_style: CursorStyle {
                shape: CursorShape::Beam,
                ..Default::default()
            },
            scrolling_history: history,
            kitty_keyboard: true,
            osc52: Osc52::Disabled,
            ..Default::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, listener)));
        (
            Self {
                edit: Default::default(),
                pointer: Default::default(),
                id: uuid::Uuid::new_v4(),
                codex_profile: None,
                wsl: None,
                started: std::time::Instant::now(),
                root: None,
                cwd: path.to_owned(),
                term,
                signals,
                size,
            },
            notices,
        )
    }

    pub fn done(&self) -> bool {
        self.signals.exited.load(Ordering::Acquire)
    }
    pub fn code(&self) -> Option<i32> {
        i32::try_from(self.signals.exit_code.load(Ordering::Acquire)).ok()
    }
    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    pub(crate) fn release_key(&self, bytes: Vec<u8>) {
        self.signals.input(bytes);
    }

    pub fn input(&self, mut bytes: Vec<u8>) -> bool {
        if !self.writable() || bytes.is_empty() {
            return false;
        }
        {
            let mut term = self.term.lock();
            self.edit.borrow_mut().prepare(&term, &mut bytes);
            term.selection = None;
            if term.grid().display_offset() != 0 {
                term.scroll_display(Scroll::Bottom);
            }
        }
        self.signals.input(bytes)
    }

    pub fn resize(&mut self, size: Size) {
        if size == self.size {
            return;
        }
        self.size = size;
        self.term.lock().resize(size);
        if let Ok(mut metric) = self.signals.size.lock() {
            *metric = size.window();
        }
        if !self.done()
            && let Some(tx) = self.signals.sender.get()
        {
            tx.resize(size);
        }
    }

    pub fn scroll(&self, scroll: Scroll) {
        self.term.lock().scroll_display(scroll);
    }
    pub fn selected(&self) -> Option<String> {
        self.term.lock().selection_to_string()
    }
    pub fn has_selection(&self) -> bool {
        self.term
            .lock()
            .selection
            .as_ref()
            .is_some_and(|s| !s.is_empty())
    }
    pub(crate) fn end_input_selection(&self) {
        self.edit.borrow_mut().end_selection();
    }
    pub fn find(&self, query: &str, newer: bool, repeat: bool) -> bool {
        self.end_input_selection();
        find_in_grid(&mut self.term.lock(), query, newer, repeat)
    }

    pub fn select(&self, col: usize, row: usize, side: Side, start: Option<SelectionType>) {
        let mut term = self.term.lock();
        let point = Point::new(
            Line(row as i32 - term.grid().display_offset() as i32),
            Column(col),
        );
        if let Some(kind) = start {
            self.end_input_selection();
            term.selection = Some(Selection::new(kind, point, side));
        } else if let Some(sel) = &mut term.selection {
            sel.update(point, side);
        }
    }

    /// 当前屏幕的文字与光标所在行，不受用户翻看回滚影响。
    pub(crate) fn screen(&self) -> (Vec<String>, usize) {
        let term = self.term.lock();
        screen_text(&term)
    }

    /// 屏幕与近期回滚中以 CLI 提示符开头的行，新的在前。正在输入的那一行不算。
    pub(crate) fn marked_lines(&self, marks: &[char], limit: usize) -> Vec<String> {
        marked_lines(&self.term.lock(), marks, limit)
    }

    /// 本机 PTY 里最先启动的进程。CLI 退出后它可能仍是可输入的 Shell。
    pub(crate) fn root_process(&self) -> Option<u32> {
        self.root
    }

    pub(crate) fn text(&self) -> String {
        let term = self.term.lock();
        term.bounds_to_string(
            Point::new(term.topmost_line(), Column(0)),
            Point::new(term.bottommost_line(), term.last_column()),
        )
    }
}

fn row_text<T: EventListener>(term: &Term<T>, row: Line) -> String {
    use alacritty_terminal::term::cell::Flags;
    let cells = &term.grid()[row];
    let mut line = String::new();
    for col in 0..term.columns() {
        let cell = &cells[Column(col)];
        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        line.push(if cell.c.is_control() { ' ' } else { cell.c });
        line.extend(cell.zerowidth().into_iter().flatten());
    }
    line.truncate(line.trim_end().len());
    line
}

fn screen_text<T: EventListener>(term: &Term<T>) -> (Vec<String>, usize) {
    let rows = (0..term.screen_lines())
        .map(|row| row_text(term, Line(row as i32)))
        .collect();
    let cursor = usize::try_from(term.grid().cursor.point.line.0).unwrap_or_default();
    (rows, cursor)
}

/// 往回最多看这么多行。
const MARKED_HISTORY: i32 = 3000;

fn marked_lines<T: EventListener>(term: &Term<T>, marks: &[char], limit: usize) -> Vec<String> {
    let grid = term.grid();
    let cursor = grid.cursor.point.line.0;
    let top = term.topmost_line().0.max(cursor - MARKED_HISTORY);
    (top..cursor)
        .rev()
        .filter(|row| {
            // 先看行首几格，绝大多数行不必取出文字。
            let cells = &grid[Line(*row)];
            (0..term.columns().min(4))
                .map(|col| cells[Column(col)].c)
                .find(|c| *c != ' ')
                .is_some_and(|c| marks.contains(&c))
        })
        .filter_map(|row| {
            let line = row_text(term, Line(row));
            let text = line.trim_start().trim_start_matches(marks);
            let words = text.strip_prefix([' ', '\u{a0}'])?.trim();
            (!words.is_empty()).then(|| words.to_owned())
        })
        .take(limit)
        .collect()
}

// 用网格原生搜索保留软换行和宽字符的坐标。只在用户提交时查找，不在每帧扫描历史。
fn find_in_grid<T: EventListener>(
    term: &mut Term<T>,
    query: &str,
    newer: bool,
    repeat: bool,
) -> bool {
    let previous = term
        .selection
        .take()
        .and_then(|s| s.to_range(term))
        .filter(|_| repeat);
    if query.is_empty() {
        return false;
    }
    let Ok(mut regex) = RegexSearch::new(&regex_syntax::escape(query)) else {
        return false;
    };
    let (origin, direction, side) = if newer {
        let point = previous.map_or_else(
            || Point::new(term.topmost_line(), Column(0)),
            |range| range.end.add(term, Boundary::None, 1),
        );
        (point, Direction::Right, Side::Left)
    } else {
        let point = previous.map_or_else(
            || Point::new(term.bottommost_line(), term.last_column()),
            |range| range.start.sub(term, Boundary::None, 1),
        );
        (point, Direction::Left, Side::Right)
    };
    let Some(found) = term.search_next(&mut regex, origin, direction, side, None) else {
        return false;
    };
    let mut selection = Selection::new(SelectionType::Simple, *found.start(), Side::Left);
    selection.update(*found.end(), Side::Right);
    term.scroll_to_point(*found.start());
    term.selection = Some(selection);
    true
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(tx) = self.signals.sender.get() {
            tx.close(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::{event::VoidListener, vte::ansi::Processor};

    #[test]
    fn codex_hooks_use_the_launching_tabs_channel() -> Result<()> {
        let runtime = Runtime {
            wsl: false,
            cmd_init: false,
            agent_key: Some("test-channel".into()),
            home: None,
            lang: Language::English,
            custom_shell: None,
            connections: Default::default(),
            history: 6000,
            status: None,
        };
        let configure = |tool, args: &[&str]| -> Result<Vec<String>> {
            let mut args = args.iter().map(|s| s.to_string()).collect();
            runtime.configure(tool, &mut args, &mut HashMap::new(), None)?;
            Ok(args)
        };
        for args in [&[][..], &["--no-daemon"], &["resume", "--last"]] {
            let actual = configure(Tool::Codex, args)?;
            assert_eq!(actual.iter().filter(|s| *s == "--no-daemon").count(), 1);
            if args.starts_with(&["resume"]) {
                assert!(actual.ends_with(&["resume".into(), "--last".into()]));
            }
        }
        for args in [
            &["--remote", "ws://localhost"][..],
            &["--remote=ws://localhost"],
        ] {
            assert!(
                !configure(Tool::Codex, args)?
                    .iter()
                    .any(|s| s == "--no-daemon")
            );
        }
        assert!(configure(Tool::Claude, &[])?.is_empty());
        Ok(())
    }

    #[test]
    fn codex_launch_preserves_scrollback_without_rewriting_explicit_options() -> Result<()> {
        let runtime = Runtime {
            wsl: false,
            cmd_init: false,
            agent_key: None,
            home: None,
            lang: Language::English,
            custom_shell: None,
            connections: Default::default(),
            history: 6000,
            status: None,
        };
        let configure = |tool, args: &[&str]| -> Result<Vec<String>> {
            let mut args = args.iter().map(|s| s.to_string()).collect();
            runtime.configure(tool, &mut args, &mut HashMap::new(), None)?;
            Ok(args)
        };
        assert_eq!(configure(Tool::Codex, &[])?, ["--no-alt-screen"]);
        assert_eq!(
            configure(Tool::Codex, &["resume", "--last"])?,
            ["--no-alt-screen", "resume", "--last"]
        );
        for args in [
            ["resume", "--no-alt-screen", "--last"],
            ["-c", "tui.alternate_screen=always", "resume"],
        ] {
            assert_eq!(configure(Tool::Codex, &args)?, args);
        }
        assert!(configure(Tool::Claude, &[])?.is_empty());
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unix_pty_resizes_and_preserves_project_proxy_and_exit_status() -> Result<()> {
        use std::time::{Duration, Instant};
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("local 中文");
        std::fs::create_dir(&dir)?;
        let runtime = Runtime {
            wsl: false,
            cmd_init: false,
            agent_key: None,
            home: None,
            lang: Language::English,
            custom_shell: None,
            connections: Default::default(),
            history: 6000,
            status: None,
        };
        let (mut session, _pulse) = Session::spawn_project(
            &dir,
            Tool::Sh,
            None,
            "",
            r#"{"http_proxy":"http://127.0.0.1:9123"}"#,
            runtime,
        )?;
        session.resize(Size {
            cols: 110,
            rows: 30,
            ..Size::INITIAL
        });
        assert!(session.input(
            b"printf 'cwd:%s\\n' \"$PWD\"; stty size; printf '%s|%s\\n' \"$HTTP_PROXY\" \"$http_proxy\"\r".to_vec()
        ));
        let deadline = Instant::now() + Duration::from_secs(12);
        while !session.text().contains("9123|http") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        let output = session.text();
        assert!(output.contains("local 中文"));
        assert!(output.contains("30 110"));
        assert!(output.contains("http://127.0.0.1:9123|http://127.0.0.1:9123"));
        assert!(session.input(b"exit 7\r".to_vec()));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !session.done() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(session.code(), Some(7));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn running_pty_keeps_snapshot_readable_until_exit() -> Result<()> {
        use std::io::Write;
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir()?;
        let mut file = tempfile::Builder::new()
            .suffix(".config.toml")
            .tempfile_in(dir.path())?;
        let path = file.path().to_owned();
        let data = b"[features]\nhooks=true";
        file.write_all(data)?;
        file.flush()?;
        let inspect = || crate::local_fs::inspect_cli_config(&path);
        assert_eq!(inspect(), Err(crate::local_fs::ConfigIssue::Busy));
        let shell = tty::Shell::new(system_program("cmd.exe"), vec!["/D".into(), "/Q".into()]);
        let (session, _) = Session::start_with_snapshot(
            dir.path(),
            shell,
            HashMap::new(),
            Some(file),
            1000,
            false,
        )?;
        assert_eq!(inspect().unwrap().as_deref(), Some(data.as_slice()));
        assert!(session.input(b"exit\r".to_vec()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !session.done() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(session.done() && !path.exists());
        Ok(())
    }

    #[test]
    fn search_scrollback_wraps_and_treats_metacharacters_literally() {
        let size = Size {
            rows: 3,
            ..Size::INITIAL
        };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, "中[1]\r\n2\r\n3\r\n4\r\n中[1]".as_bytes());
        assert!(find_in_grid(&mut term, "中[1]", false, false));
        assert_eq!(term.selection_to_string().as_deref(), Some("中[1]"));
        assert_eq!(term.grid().display_offset(), 0);
        assert!(find_in_grid(&mut term, "中[1]", false, true));
        assert_eq!(term.grid().display_offset(), 2);
        assert!(find_in_grid(&mut term, "中[1]", true, true));
        assert_eq!(term.grid().display_offset(), 0);
        assert!(find_in_grid(&mut term, "中[1]", true, true));
        assert_eq!(term.grid().display_offset(), 2);
        assert!(!find_in_grid(&mut term, ".*", false, false));
        assert!(term.selection.is_none());
    }

    #[test]
    fn screen_text_ignores_scrollback_and_wide_cell_tails() {
        let size = Size {
            rows: 3,
            ..Size::INITIAL
        };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, "1\r\n2\r\n中a  \r\n❯ 好".as_bytes());
        let expected = (vec!["2".to_owned(), "中a".into(), "❯ 好".into()], 2);
        assert_eq!(screen_text(&term), expected);
        term.scroll_display(Scroll::Top);
        assert_eq!(screen_text(&term), expected);
    }

    #[test]
    fn marked_lines_reach_into_scrollback_but_skip_the_input_line() {
        let size = Size {
            rows: 3,
            ..Size::INITIAL
        };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(
            &mut term,
            "› 第一句\r\n• 回复\r\n›紧挨着\r\n  › 第二句\r\n• 回复\r\n› 还没发".as_bytes(),
        );
        assert_eq!(marked_lines(&term, &['›'], 8), ["第二句", "第一句"]);
        assert_eq!(marked_lines(&term, &['›'], 1), ["第二句"]);
    }

    #[test]
    fn split_utf8_ansi_and_wide_cells() {
        let mut term = Term::new(Config::default(), &Size::INITIAL, VoidListener);
        let mut parser: Processor = Processor::new();
        for byte in "\x1b[31m中A\x1b[0m".as_bytes() {
            parser.advance(&mut term, std::slice::from_ref(byte));
        }
        assert_eq!(term.grid()[Line(0)][Column(0)].c, '中');
        assert_eq!(term.grid()[Line(0)][Column(2)].c, 'A');
        assert_eq!(term.grid().cursor.point.column, Column(3));
    }

    #[test]
    #[cfg(windows)]
    fn powershell_burst_preserves_order_with_one_unread_wakeup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("PS 中文");
        std::fs::create_dir(&dir)?;
        let program = tty::Shell::new(
            system_program("WindowsPowerShell\\v1.0\\powershell.exe"),
            ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command",
             "[Console]::WriteLine($PWD.Path); 1..500 | ForEach-Object { [Console]::WriteLine('line:' + $_ + ';') }"]
                .map(String::from).into(),
        );
        let (session, wakeups) = Session::start(&dir, program, HashMap::new())?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !session.done() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert_eq!(session.code(), Some(0));
        assert_eq!(wakeups.len(), 1);
        let output = session.text();
        assert!(output.contains("PS 中文"));
        let mut lines = output.lines().filter(|s| s.starts_with("line:"));
        for n in 1..=500 {
            assert_eq!(lines.next(), Some(format!("line:{n};").as_str()));
        }
        assert_eq!(lines.next(), None);
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn conpty_burst_keeps_reading_without_input_or_process_exit() -> Result<()> {
        use std::time::{Duration, Instant};
        let tmp = tempfile::tempdir()?;
        let script = r#"
            $body = 'abcdefghijklmnopqrstuvwxyz0123456789' * 2
            $rows = (1..2200 | ForEach-Object { 'row:' + $_ + ';' + $body }) -join [Environment]::NewLine
            while (!(Test-Path go)) { Start-Sleep -Milliseconds 20 }
            [Console]::WriteLine($rows)
            New-Item first.done | Out-Null
            while (!(Test-Path next)) { Start-Sleep -Milliseconds 20 }
            [Console]::WriteLine('AFTER-BURST')
            [Console]::ReadLine() | Out-Null
        "#;
        let program = tty::Shell::new(
            system_program("WindowsPowerShell\\v1.0\\powershell.exe"),
            [
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                script,
            ]
            .map(String::from)
            .into(),
        );
        let (session, wakeups) = Session::start(tmp.path(), program, HashMap::new())?;
        // 让首批输出积存在 ConPTY 读缓冲中，后续输出由文件触发，避免输入唤醒。
        let deadline = Instant::now() + Duration::from_secs(10);
        {
            let _lease = session.term.lease();
            std::fs::write(tmp.path().join("go"), "")?;
            while !tmp.path().join("first.done").exists() {
                assert!(Instant::now() < deadline && !session.done());
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let wait_for = |marker: &str| {
            loop {
                assert!(!session.done(), "unexpected exit before {marker}");
                assert!(
                    Instant::now() < deadline,
                    "missing wakeup or output: {marker}"
                );
                if wakeups.try_recv().is_ok() && session.text().contains(marker) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait_for("row:2200;");
        std::fs::write(tmp.path().join("next"), "")?;
        wait_for("AFTER-BURST");
        let output = session.text();
        let mut rows = output.lines().filter(|s| s.starts_with("row:"));
        let body = "abcdefghijklmnopqrstuvwxyz0123456789".repeat(2);
        for i in 1..=2200 {
            assert_eq!(rows.next(), Some(format!("row:{i};{body}").as_str()));
        }
        assert_eq!(rows.next(), None);
        assert!(session.input(b"\r".to_vec()));
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn explicit_shell_uses_its_executable_and_rejects_cli_arguments() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let spawn = |args: &str, custom_shell| {
            Session::spawn_project(
                dir.path(),
                Tool::CustomShell(7),
                None,
                args,
                r#"{"CLI_MANAGER_PREFERENCE_TEST":"custom-ok"}"#,
                Runtime {
                    wsl: false,
                    cmd_init: false,
                    agent_key: None,
                    home: None,
                    custom_shell,
                    lang: Language::English,
                    connections: Default::default(),
                    status: None,
                    history: 1000,
                },
            )
        };
        let cmd = std::path::PathBuf::from(system_program("cmd.exe").trim_matches('"'));
        assert!(spawn("", None).is_err());
        assert!(spawn("--help", Some(cmd.clone())).is_err());
        let (session, _) = spawn("", Some(cmd))?;
        assert!(session.input(b"@echo off\recho %CLI_MANAGER_PREFERENCE_TEST%\r".to_vec()));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !session.text().contains("custom-ok") && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert!(session.text().contains("custom-ok"));
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn project_proxy_is_snapshotted_and_manual_values_win_in_new_conpty_sessions() -> Result<()> {
        use crate::connections::{Connections, ProjectProxy};
        let folder = tempfile::tempdir()?;
        let settings: Connections = serde_json::from_str(
            r#"{"global":{"Custom":{"url":"http://localhost:45678","bypass":".global"}},"cli":{"codex":"Direct"}}"#,
        )?;
        let project: ProjectProxy = serde_json::from_str(
            r#"{"Custom":{"url":"socks5h://127.0.0.1:5555","bypass":".local"}}"#,
        )?;
        let open = |proxy: &ProjectProxy| {
            let runtime = Runtime {
                wsl: false,
                cmd_init: false,
                agent_key: None,
                home: None,
                lang: Language::English,
                custom_shell: None,
                connections: settings.for_launch(proxy, Tool::Cmd, Some("codex --help")),
                history: 100,
                status: None,
            };
            Session::spawn_project(
                folder.path(),
                Tool::Cmd,
                None,
                "",
                r#"{"HTTPS_PROXY":"manual"}"#,
                runtime,
            )
        };
        let (first, _) = open(&project)?;
        let (second, _) = open(&ProjectProxy::Follow)?;
        let (third, _) = open(&ProjectProxy::Global)?;
        std::fs::write(
            folder.path().join("observe.cmd"),
            "@echo [%HTTP_PROXY%][%HTTPS_PROXY%][%NO_PROXY%]>%1.txt\r\n",
        )?;
        for (name, session) in [("project", &first), ("agent", &second), ("global", &third)] {
            assert!(session.input(format!(".\\observe.cmd {name}\r").into_bytes()));
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        for (name, expected) in [
            (
                "project",
                "[socks5h://127.0.0.1:5555][manual][localhost,127.0.0.1,::1,.local]",
            ),
            ("agent", "[][manual][]"),
            (
                "global",
                "[http://localhost:45678][manual][localhost,127.0.0.1,::1,.global]",
            ),
        ] {
            let file = folder.path().join(format!("{name}.txt"));
            while std::fs::read_to_string(&file).is_ok_and(|value| value.trim().is_empty())
                || !file.exists()
            {
                assert!(
                    std::time::Instant::now() < until,
                    "unexpected {name} proxy environment"
                );
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            assert_eq!(std::fs::read_to_string(file)?.trim(), expected);
        }
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn project_path_finds_tools_and_keeps_system_commands() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let bin = folder.path().join("工具 bin");
        std::fs::create_dir(&bin)?;
        std::fs::write(
            bin.join("fd-path-probe.cmd"),
            "@where.exe cmd.exe >nul && echo found>\"%~dp0ok.txt\"\r\n",
        )?;
        let env = serde_json::json!({
            "PATH": format!("{};${{env:PATH}}", bin.display())
        })
        .to_string();
        let (session, _) = Session::spawn_project(
            folder.path(),
            Tool::PowerShell,
            None,
            "",
            &env,
            Runtime {
                wsl: false,
                cmd_init: false,
                agent_key: None,
                home: None,
                lang: Language::English,
                custom_shell: None,
                connections: Default::default(),
                history: 100,
                status: None,
            },
        )?;
        assert!(session.input(b"fd-path-probe\r".to_vec()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !bin.join("ok.txt").exists() {
            assert!(
                !session.done() && std::time::Instant::now() < deadline,
                "{}",
                session.text()
            );
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn cmd_startup_runs_once_in_project_and_keeps_shell_open() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let runtime = Runtime {
            wsl: false,
            cmd_init: true,
            agent_key: None,
            home: None,
            lang: Language::English,
            custom_shell: None,
            connections: serde_json::from_str(
                r#"{"global":{"Custom":{"url":"http://127.0.0.1:7788","bypass":""}}}"#,
            )?,
            history: 100,
            status: None,
        };
        let (session, _) = Session::spawn_project(
            folder.path(),
            Tool::Cmd,
            None,
            "",
            r#"{"FD_TEST_LAUNCH":"ready"}"#,
            runtime,
        )?;
        let command = startup::input(
            "echo hello && ^\r\n echo %FD_TEST_LAUNCH% %HTTP_PROXY% >>result.txt",
            Tool::Cmd,
        )
        .unwrap();
        assert!(session.input(command));
        let path = folder.path().join("result.txt");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while std::fs::read_to_string(&path)
            .ok()
            .is_none_or(|s| s.trim().is_empty())
        {
            assert!(!session.done() && std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert_eq!(
            std::fs::read_to_string(path)?.trim(),
            "ready http://127.0.0.1:7788"
        );
        assert!(!session.done());
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn real_conpty_routes_input_resizes_and_exits() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("local 中文");
        std::fs::create_dir(&dir)?;
        let runtime = || Runtime {
            wsl: false,
            cmd_init: false,
            agent_key: None,
            home: None,
            lang: Language::English,
            custom_shell: None,
            connections: Default::default(),
            history: 6000,
            status: None,
        };
        let (mut a, _) = Session::spawn_project(
            &dir,
            Tool::Cmd,
            None,
            "",
            r#"{"CLI_MANAGER_TEST_MODE":"test-local"}"#,
            runtime(),
        )?;
        let (b, _) = Session::spawn_project(tmp.path(), Tool::Cmd, None, "", "", runtime())?;
        a.resize(Size {
            cols: 110,
            rows: 30,
            ..Size::INITIAL
        });
        assert!(a.input(
            b"@echo off\rset /a 2000+59\recho %CLI_MANAGER_TEST_MODE%\recho _A_%CD%\r".to_vec()
        ));
        assert!(b.input(b"@echo off\recho %CLI_MANAGER_TEST_MODE%\recho _B_%CD%\r".to_vec()));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(12);
        while !(a.text().contains("_A_") && a.text().contains("2059") && b.text().contains("_B_"))
            && std::time::Instant::now() < until
        {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert!(
            a.text().contains("2059") && a.text().contains("local 中文"),
            "{:?}",
            a.text()
        );
        assert!(b.text().contains("_B_") && !b.text().contains("2059"));
        assert!(a.text().contains("test-local") && !b.text().contains("test-local"));
        assert!(!a.text().contains("_B_"));
        assert_eq!(a.term.lock().columns(), 110);
        assert!(a.input(b"exit 7\r".to_vec()));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !a.done() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        assert!(a.done() && !b.done());
        assert_eq!(a.code(), Some(7));
        Ok(())
    }
}
