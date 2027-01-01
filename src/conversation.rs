//! 对话视图：把正在运行的 Claude Code / Codex / Antigravity CLI 终端换一种方式显示和输入。
//! 在「设置 → 对话模式」开关。内容来自本机原生记录，输入写回同一个 PTY，
//! 不另起进程，也不把会话内容交给插件。
mod box_grid;
mod composer;
mod dial;
mod feed;
mod file_index;
mod footer;
mod gallery;
mod identity;
pub(crate) mod locate;
pub(crate) mod markdown;
mod mention;
pub(crate) mod mermaid;
pub(crate) use mermaid::MermaidZoom;
mod message;
mod pet;
mod process;
mod queue;
mod rail;
mod recall;
mod selection;
mod steps;
mod timeline;
mod view;

use crate::{
    cli::{
        self,
        log::{Body, Progress},
        screen::{Back, Engine, Screen, WriteIn},
    },
    keys,
    model::Tool,
    settings::{Conversation, Event},
    subagents::Source,
    workspace::Workspace,
};
use alacritty_terminal::term::TermMode;
use composer::Composer;
use feed::{Feed, Snapshot};
pub(crate) use footer::context_pie;
pub(crate) use gallery::Viewing;
pub(crate) use pet::preview_sprite;
pub(crate) use view::WidthDrag;
use gpui::{AppContext, Context, FollowMode, ListAlignment, ListState, ScrollHandle, px};
use queue::Queued;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

/// 有动静时读得勤一些，回复和步骤一写下就显示。
const POLL_BUSY: Duration = Duration::from_millis(120);
const POLL: Duration = Duration::from_millis(320);
const HIDDEN: Duration = Duration::from_millis(1200);
/// Codex 靠约 60 ms 的停顿判断一次粘贴结束，提交键要和正文分开发。
const SUBMIT: Duration = Duration::from_millis(180);
/// 图片与文字之间的停顿，理由同上。
const PIECE: Duration = SUBMIT;
const RECHECK: Duration = Duration::from_secs(4);
/// 刚打开的终端等 CLI 启动这么久，之后还没有才算没启动起来。
const BOOT: Duration = Duration::from_secs(30);
/// 连续空闲这么久才发排队的消息，避开一轮之内的短暂停顿。
const SETTLED: Duration = Duration::from_millis(900);
/// 找记录的间隔；试过多次仍没有就放慢。
const SEARCH: Duration = Duration::from_millis(1200);
const SEARCH_SLOW: Duration = Duration::from_secs(8);
const SEARCH_TRIES: u32 = 15;
/// 发出这么久还没找到记录，就不再当作正常的等待。
const LOST: i64 = 12_000;
/// 一轮结束这么久，插队的消息还没写进记录，就不再等。
const STALE: Duration = Duration::from_secs(5);
/// 本地命令可能不写记录，等这么久就不再显示「发送中」。
const UNCONFIRMED: Duration = Duration::from_secs(20);

/// 每个终端标签一份，随标签释放。
#[derive(Default)]
pub(crate) struct Chat {
    /// 用户对这个标签的选择；没选过时跟随设置。
    shown: Option<bool>,
    view: Option<Box<View>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Fold {
    Turn,
    Group,
    Step,
    Output,
    Thought,
    Prompt,
    Outcome,
    Details,
    MermaidSource,
}

struct Pending {
    text: String,
    since: Instant,
    /// 发送前记录里的提问条数，增加后说明已经写入。
    sent: usize,
}

/// 最近一次从这里发出的内容，用来认出它写进了哪份记录。
struct Asked {
    text: String,
    /// 显示用，附件收成占位。
    shown: String,
    at: i64,
}

/// 没有 Hook 时自己找记录的进度。
#[derive(Default)]
struct Search {
    at: Option<Instant>,
    tries: u32,
    /// 上次所用的证据，没有新证据就不必再找。
    clue: Option<(Option<String>, i64)>,
    settled: bool,
}

struct View {
    life: Arc<()>,
    source: Option<Source>,
    /// 自己找到的记录。Hook 或手动关联报上来之后以它们为准。
    found: Option<Source>,
    /// 从这里开了新会话（`/clear` 等）后离开的那些，与最近一次的时刻。新记录要等下一句话才有。
    left: Vec<String>,
    left_at: i64,
    search: Search,
    asked: Option<Asked>,
    /// 已经发出消息却迟迟找不到记录。
    lost: bool,
    snapshot: Option<Snapshot>,
    failed: bool,
    screen: Screen,
    /// 状态行上最近一次读到的模型与上下文用量。
    footer: (Option<Engine>, Option<u8>),
    /// CLI 仍在前台。Windows 上它退出后，同一个 PTY 会回到 PowerShell。
    alive: bool,
    /// 见过 CLI 的进程或界面。终端先启动 Shell，再由它启动 CLI，此前不算退出。
    begun: bool,
    /// 还在等 CLI 画出界面，此时发出的消息先排队。
    booting: bool,
    /// 终端里跑的是不是标签写的那个 CLI。
    identity: identity::Identity,
    working: bool,
    idle_since: Option<Instant>,
    /// 本轮开始的毫秒时间，用于计时。
    turn: Option<i64>,
    list: ListState,
    folds: HashMap<(Fold, u64), bool>,
    composer: Composer,
    pending: Option<Pending>,
    /// 插进本轮、CLI 还没收下的几句。
    inserted: Vec<Pending>,
    sending: bool,
    queue: VecDeque<Queued>,
    paused: bool,
    next: u64,
    pick: Option<usize>,
    /// 提问卡片里的行内手动输入框。
    answer: crate::find::Line,
    /// 刻度上悬停的那一轮；有值时浮出清单。
    rail: Option<usize>,
    rail_scroll: ScrollHandle,
    /// 任务清单是否展开、「+」菜单是否打开。
    dock: bool,
    adding: bool,
    /// 点开的附件小卡，与刚点别处关掉的那颗。
    card: Option<gallery::Card>,
    dismissed: Option<(String, Instant)>,
    /// 打「@」弹出的文件清单。
    mention: mention::Mention,
    /// 模型与思考强度的面板。
    dial: dial::Dial,
    pet: pet::Pet,
    /// 对话区的宽度，内容栏跟着变宽。
    width: Rc<Cell<f32>>,
    /// 对话区左缘自定义宽度手柄是否悬停中。
    width_handle_hovered: bool,
    /// 左缘宽度手柄对应的鼠标本地纵坐标（相对滚动画布顶部）。
    width_handle_y: Option<f32>,
    /// 左缘宽度手柄触发条的窗口坐标与高度 `(top, height)`。
    width_handle_bounds: Rc<Cell<(f32, f32)>>,
    /// 对话正文与气泡的跨块只读选区。
    selection: Option<selection::ChatSelection>,
    /// 本帧可见的可划选片段排版缓存。
    selection_registry: selection::VisibleRegistry,
    /// 工作区文件后台索引与单条回复的解析缓存（随代数刷新）。
    file_index_root: Option<PathBuf>,
    file_index: Option<Arc<file_index::FileIndex>>,
    file_index_gen: u64,
    file_index_at: Option<Instant>,
    file_index_scanning: bool,
    resolved_replies: RefCell<HashMap<(u64, usize, usize, u64), Arc<Vec<markdown::Block>>>>,
}

/// 一次后台读取需要的输入。
struct Job {
    source: Option<Source>,
    remote_buf: Option<std::sync::Arc<std::sync::RwLock<crate::remote::RemoteLogBuffer>>>,
    remote_runs: Option<process::Runs>,
    root: Option<u32>,
    /// 多久核对一次 CLI 进程。
    recheck: Duration,
    tool: Tool,
    clue: Option<locate::Clue>,
}

fn map_remote_process(
    ps: &crate::plugins::remote_terminal::RemoteProcessState,
) -> Option<process::Runs> {
    match ps.state.as_str() {
        "own" => Some(process::Runs::Own),
        "host" => Some(process::Runs::Host(0)),
        "other" => Some(process::Runs::Other(crate::remote::parse_remote_tool(
            ps.other_tool.as_deref().unwrap_or(""),
        ))),
        "nothing" => Some(process::Runs::Nothing),
        _ => None,
    }
}

/// 能可靠对应到原生记录的 CLI。
fn supported(tool: Tool) -> bool {
    cli::adapter(tool).is_some()
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

impl View {
    fn new() -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        Self {
            life: Arc::new(()),
            source: None,
            found: None,
            left: Vec::new(),
            left_at: 0,
            search: Search::default(),
            asked: None,
            lost: false,
            snapshot: None,
            failed: false,
            screen: Screen::default(),
            footer: (None, None),
            alive: true,
            begun: false,
            booting: true,
            identity: identity::Identity::default(),
            working: false,
            idle_since: None,
            turn: None,
            list,
            folds: HashMap::new(),
            composer: Composer::default(),
            pending: None,
            inserted: Vec::new(),
            sending: false,
            queue: VecDeque::new(),
            paused: false,
            next: 0,
            pick: None,
            answer: crate::find::Line::default(),
            rail: None,
            rail_scroll: ScrollHandle::new(),
            dock: false,
            adding: false,
            card: None,
            dismissed: None,
            mention: mention::Mention::default(),
            dial: dial::Dial::default(),
            pet: pet::Pet::default(),
            width: Rc::default(),
            width_handle_hovered: false,
            width_handle_y: None,
            width_handle_bounds: Rc::default(),
            selection: None,
            selection_registry: selection::VisibleRegistry::default(),
            file_index_root: None,
            file_index: None,
            file_index_gen: 0,
            file_index_at: None,
            file_index_scanning: false,
            resolved_replies: RefCell::new(HashMap::new()),
        }
    }

    /// 模型与强度读不到时沿用上一次的。Codex 换到 Max、Ultra 时，用约两秒的动画盖住状态行；
    /// Claude Code 只在启动标题里写模型，会被滚走，强度也只显示几秒。
    fn keep_footer(&mut self, screen: &mut Screen, live: bool) {
        if screen.waiting_user() {
            return;
        }
        let (engine, context) = &mut self.footer;
        if let Some(shown) = &mut screen.engine {
            if live {
                self.dial.caught_up(shown);
            }
            if let Some(old) = engine.as_ref().filter(|old| old.model == shown.model)
                && shown.effort.is_none()
            {
                shown.effort.clone_from(&old.effort);
            }
            *engine = screen.engine.clone();
        } else {
            screen.engine.clone_from(engine);
        }
        if live {
            *context = screen.context.or(*context);
            screen.context = *context;
        }
    }

    /// 记下 CLI 进程此刻在不在，返回有没有变化。
    fn observe(&mut self, runs: process::Runs, age: Duration) -> bool {
        self.identity.process(runs);
        let running = matches!(runs, process::Runs::Own | process::Runs::Host(_));
        self.begun |= running;
        let alive = running || (!self.begun && age < BOOT);
        std::mem::replace(&mut self.alive, alive) != alive
    }

    fn folded(&self, fold: Fold, key: u64, default: bool) -> bool {
        self.folds.get(&(fold, key)).copied().unwrap_or(default)
    }

    pub(super) fn resolved_blocks(
        &self,
        item_id: u64,
        blocks: &[markdown::Block],
    ) -> Arc<Vec<markdown::Block>> {
        let key = (
            item_id,
            blocks.as_ptr() as usize,
            blocks.len(),
            self.file_index_gen,
        );
        if let Some(hit) = self.resolved_replies.borrow().get(&key) {
            return Arc::clone(hit);
        }
        let built = markdown::resolve_blocks_for_index(blocks, self.file_index.as_deref());
        let mut cache = self.resolved_replies.borrow_mut();
        if cache.len() >= 256 {
            cache.clear();
        }
        cache.insert(key, Arc::clone(&built));
        built
    }

    /// 换了会话（/clear、/resume）就从头显示，输入框与排队照旧。
    fn retarget(&mut self, source: Option<Source>) -> bool {
        if self.source == source {
            return false;
        }
        // 换到另一份记录时，上一份里的话不再挂在下面。
        if self.source.is_some() {
            self.asked = None;
        }
        self.source = source;
        self.snapshot = None;
        self.failed = false;
        self.pending = None;
        self.folds.clear();
        self.rail = None;
        self.answer = crate::find::Line::default();
        self.selection = None;
        self.selection_registry.clear();
        self.resolved_replies.borrow_mut().clear();
        self.list.reset(0);
        self.list.set_follow_mode(FollowMode::Tail);
        true
    }

    /// 开了新会话，不再显示原来那份。
    fn leave(&mut self) {
        let Some(source) = self.source.clone() else {
            return;
        };
        self.left.push(source.parent);
        self.left_at = now();
        self.found = None;
        self.search = Search::default();
        self.retarget(None);
    }

    fn accept(&mut self, next: Snapshot) {
        let old = self.snapshot.as_ref();
        let rows = old.map_or(0, |s| s.rows.len());
        // 只重排真正变了的行，翻看旧内容时位置不跳。末行会随进度换样子，总是重排。
        let same = old.map_or(0, |old| {
            old.rows
                .iter()
                .zip(next.rows.iter())
                .take(rows.saturating_sub(1))
                .take_while(|(a, b)| a == b && view::unchanged(old, &next, &a.shape))
                .count()
        });
        self.list.splice(same..rows, next.rows.len() - same);
        if self
            .pending
            .as_ref()
            .is_some_and(|pending| next.sent > pending.sent)
        {
            self.pending = None;
        }
        // Codex 会把插队的几句合成一句写下，不能一句对一句地数。
        self.inserted.retain(|item| next.sent <= item.sent);
        self.failed = false;
        self.snapshot = Some(next);
    }

    /// 记录、屏幕与 Hook 三处线索合成一个结论。
    fn busy(&self, started: i64, hook: Option<Event>) -> bool {
        if !self.alive || self.screen.waiting_user() || self.screen.idle {
            return false;
        }
        if self.screen.busy || self.screen.compacting {
            return true;
        }
        let Some(snapshot) = &self.snapshot else {
            return matches!(hook, Some(Event::Running));
        };
        // 续聊时旧记录可能停在半轮，只认本次启动之后的进展。之后写下的本地命令与提示不算。
        snapshot.progress != Progress::Idle
            && snapshot.active.is_some_and(|at| at >= started)
            && !matches!(
                hook,
                Some(Event::Finished | Event::Failure | Event::Interrupted)
            )
    }

    fn update_turn(&mut self, busy: bool) -> bool {
        if busy == self.working {
            return false;
        }
        self.working = busy;
        if busy {
            self.pet.renew();
        } else {
            self.dock = false;
        }
        self.idle_since = (!busy).then(Instant::now);
        self.turn = busy.then(now);
        let rows = self.list.item_count();
        self.list.remeasure_items(rows.saturating_sub(1)..rows);
        true
    }

    /// 当前选中了菜单里的手动填写项。
    pub(super) fn menu_write_in(&self) -> Option<(usize, WriteIn)> {
        let menu = self.screen.menu.as_ref().filter(|_| self.alive)?;
        let picked = self
            .pick
            .filter(|i| *i < menu.choices.len())
            .unwrap_or(menu.selected);
        let write_in = menu.choices.get(picked)?.write_in?;
        Some((picked, write_in))
    }

    /// 提问卡片里的行内输入框当前是否处于活跃输入态。
    pub(super) fn card_input_active(&self) -> bool {
        self.alive && (self.screen.is_asking() || self.menu_write_in().is_some())
    }

    /// 本轮从哪一刻算起：刚发出的那句，或记录里最后一句提问。
    fn since(&self) -> Option<i64> {
        if let Some(pending) = &self.pending {
            let spent = i64::try_from(pending.since.elapsed().as_millis()).ok()?;
            return Some(now() - spent);
        }
        self.snapshot
            .as_ref()
            .filter(|snapshot| snapshot.progress != Progress::Idle)
            .and_then(|snapshot| {
                snapshot.items.iter().rev().find_map(|item| {
                    matches!(
                        item.body,
                        Body::Prompt {
                            inserted: false,
                            ..
                        }
                    )
                    .then_some(item.at)
                    .flatten()
                })
            })
            .or(self.turn)
    }
}

impl Workspace {
    pub(crate) fn chat_options(&self) -> Conversation {
        self.prefs.appearance.conversation()
    }

    fn chat_footer_active(&self) -> bool {
        self.page == crate::workspace::Page::Desk && self.chat_framed()
    }

    pub(crate) fn chat_footer_needs_report(&self) -> bool {
        self.chat_footer_active() && self.chat_options().footer_needs_report()
    }

    pub(crate) fn chat_footer_needs_composition(&self) -> bool {
        self.chat_footer_active() && self.chat_options().footer_needs_composition()
    }

    pub(crate) fn chat_footer_needs_daily(&self) -> bool {
        self.chat_footer_active() && self.chat_options().footer_needs_daily()
    }

    pub(crate) fn chat_footer_needs_git(&self) -> bool {
        self.chat_footer_active() && self.chat_options().footer_needs_git()
    }

    pub(crate) fn remeasure_chats(&mut self) {
        for tab in &mut self.tabs {
            if let Some(view) = tab.chat.view.as_deref_mut() {
                let rows = view.list.item_count();
                view.list.remeasure_items(0..rows);
            }
        }
    }

    pub(crate) fn chat_available(&self, id: u64) -> bool {
        self.chat_options().enabled
            && self.tab(id).is_some_and(|tab| {
                supported(tab.tool) && !tab.is_plugin() && tab.session().is_some()
            })
    }

    /// 没手动切换过的终端一律按设置，不看装没装 Hook、会话找没找到。
    /// 终端里跑的不是这个 CLI 时例外，无论怎么切换过都只显示终端。
    pub(crate) fn chat_shown(&self, id: u64) -> bool {
        self.chat_available(id)
            && !self.chat(id).is_some_and(|view| view.identity.stray())
            && self
                .tab(id)
                .and_then(|tab| tab.chat.shown)
                .unwrap_or(self.chat_options().start)
    }

    /// 即将显示对话：终端还在创建。先按对话的底色等一下，不闪出终端。
    pub(crate) fn chat_opening(&self, tab: &crate::workspace::Tab) -> bool {
        self.chat_options().starts()
            && supported(tab.tool)
            && !tab.is_plugin()
            && tab.chat.shown != Some(false)
            && matches!(tab.process, crate::workspace::Process::Starting)
    }

    fn chat(&self, id: u64) -> Option<&View> {
        self.tab(id)?.chat.view.as_deref()
    }

    pub(crate) fn chat_alive(&self, id: u64) -> bool {
        self.chat(id).is_some_and(|view| view.alive)
    }

    pub(crate) fn chat_found_source(&self, id: u64) -> Option<Source> {
        self.chat(id)?.found.clone()
    }

    fn chat_mut(&mut self, id: u64) -> Option<&mut View> {
        self.tabs
            .iter_mut()
            .find(|tab| tab.id == id)?
            .chat
            .view
            .as_deref_mut()
    }

    pub(crate) fn show_chat(&mut self, id: u64, shown: bool, cx: &mut Context<Self>) {
        if shown && let Some(reason) = self.chat_barrier(id) {
            self.show(reason, cx);
            return;
        }
        if !self.chat_available(id) {
            self.show(
                self.t(
                    "对话视图仅支持运行中的 Claude Code、Codex 与 Antigravity CLI 终端",
                    "Conversation view supports running Claude Code, Codex and Antigravity CLI terminals only",
                ),
                cx,
            );
            return;
        }
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.chat.shown = Some(shown);
        }
        if shown {
            self.chat_recall(id, cx);
        }
        self.chat_swapped(cx);
    }

    /// 两种视图互换后，原来那边的选区、查找与输入法内容不再有意义。
    fn chat_swapped(&mut self, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.selecting = None;
        self.find = None;
        for tab in &mut self.tabs {
            if let Some(view) = tab.chat.view.as_deref_mut() {
                view.selection = None;
            }
        }
        cx.notify();
    }

    /// 命令面板与终端右键菜单里的切换项；这个终端没有对话可切时返回 None。
    pub(crate) fn chat_toggle_label(&self, id: u64) -> Option<&'static str> {
        self.chat_offered(id).then(|| {
            if self.chat_shown(id) {
                self.t("切换到终端", "Switch to terminal")
            } else {
                self.t("切换到对话", "Switch to conversation")
            }
        })
    }

    pub(crate) fn toggle_chat(&mut self, id: u64, cx: &mut Context<Self>) {
        self.show_chat(id, !self.chat_shown(id), cx);
    }

    /// 渲染前调用：为要显示的标签建立视图，关闭对话模式后立即收回。
    pub(crate) fn sync_chats(&mut self, cx: &mut Context<Self>) {
        let enabled = self.chat_options().enabled;
        let mut start = Vec::new();
        for index in 0..self.tabs.len() {
            let id = self.tabs[index].id;
            if !enabled {
                self.tabs[index].chat.view = None;
            } else if self.tabs[index].chat.view.is_none()
                && self.visible(id)
                && self.chat_shown(id)
            {
                self.tabs[index].chat.view = Some(Box::new(View::new()));
                start.push(id);
            }
        }
        for id in start {
            self.watch_chat(id, cx);
            self.chat_recall(id, cx);
            self.chat_index_files(id, cx);
        }
    }

    fn chat_index_root(&self, id: u64) -> Option<PathBuf> {
        if let Some(session) = self.session(id) {
            if let Some(place) = &session.wsl {
                if let Some(host) = place.host_path(&session.cwd.to_string_lossy()) {
                    return Some(host);
                }
            } else {
                return Some(session.cwd.clone());
            }
        }
        self.tab(id)
            .and_then(|t| self.prefs.project(t.project))
            .map(|p| p.path.clone())
            .or_else(|| self.project_dir().map(Path::to_owned))
    }

    fn chat_index_files(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.chat(id).is_none() {
            return;
        }
        let Some(root) = self.chat_index_root(id) else {
            return;
        };
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        if view.file_index_scanning {
            return;
        }
        view.file_index_scanning = true;
        let scan_root = root.clone();
        let life = Arc::downgrade(&view.life);
        let task = cx.background_spawn(async move { file_index::scan(root, life) });
        cx.spawn(async move |this, cx| {
            let index = task.await;
            let _ = this.update(cx, |ui, cx| {
                if let Some(view) = ui.chat_mut(id) {
                    view.file_index_scanning = false;
                    view.file_index_root = Some(scan_root);
                    view.file_index = Some(Arc::new(index));
                    view.file_index_gen = view.file_index_gen.saturating_add(1);
                    view.file_index_at = Some(Instant::now());
                    view.resolved_replies.borrow_mut().clear();
                    let rows = view.list.item_count();
                    view.list.remeasure_items(0..rows);
                    if ui.visible(id) {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn watch_chat(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.chat(id) else { return };
        let life = Arc::downgrade(&view.life);
        cx.spawn(async move |this, cx| {
            let mut feed: Option<Feed> = None;
            let mut checked: Option<Instant> = None;
            while life.strong_count() > 0 {
                let Ok(job) = this.update(cx, |ui, cx| ui.chat_tick(id, cx)) else {
                    break;
                };
                let Some(job) = job else {
                    cx.background_executor().timer(HIDDEN).await;
                    continue;
                };
                if let Some(ref rbuf) = job.remote_buf {
                    if !feed.as_ref().is_some_and(|f| f.is_same_remote(rbuf)) {
                        feed = Some(Feed::new_remote(job.tool, rbuf.clone()));
                    }
                } else if feed.as_ref().and_then(Feed::source) != job.source.as_ref() {
                    feed = job.source.clone().map(Feed::new);
                }
                let root = job
                    .root
                    .filter(|_| checked.is_none_or(|at| at.elapsed() >= job.recheck));
                let token = life.clone();
                let mut work = feed.take();
                let looked = job.clue.is_some();
                let remote_runs = job.remote_runs;
                let (back, result, alive, found) = cx
                    .background_executor()
                    .spawn(async move {
                        let alive =
                            remote_runs.or_else(|| root.map(|root| process::look(root, job.tool)));
                        let result = work
                            .as_mut()
                            .map(|feed| feed.poll(|| token.strong_count() > 0));
                        let found = job
                            .clue
                            .and_then(|clue| locate::find(&clue, || token.strong_count() > 0));
                        (work, result, alive, found)
                    })
                    .await;
                feed = back;
                if alive.is_some() {
                    checked = Some(Instant::now());
                }
                let more =
                    matches!(&result, Some(Ok(Some(snapshot))) if snapshot.more) || found.is_some();
                let source = feed.as_ref().and_then(|feed| feed.source().cloned());
                if this
                    .update(cx, |ui, cx| {
                        if looked {
                            ui.chat_located(id, found);
                        }
                        ui.chat_loaded(id, source, result, alive, cx)
                    })
                    .is_err()
                {
                    break;
                }
                if !more {
                    let busy = this.update(cx, |ui, _| {
                        ui.chat(id).is_some_and(|view| {
                            view.working
                                || view.sending
                                || view.pending.is_some()
                                || view.screen.waiting_user()
                        })
                    });
                    let pace = if matches!(busy, Ok(true)) {
                        POLL_BUSY
                    } else {
                        POLL
                    };
                    cx.background_executor().timer(pace).await;
                }
            }
        })
        .detach();
    }

    /// 更新屏幕线索并推进排队。看不见且没有排队时不读记录。
    fn chat_tick(&mut self, id: u64, cx: &mut Context<Self>) -> Option<Job> {
        let shown = self.visible(id) && self.chat_shown(id);
        // 自动改用终端后继续看着，认出来就恢复。
        let away = self.visible(id) && self.chat(id)?.identity.stray();
        if !shown && !away && self.chat(id)?.queue.is_empty() {
            return None;
        }
        let hook = self.tab_hook_event(id);
        if self.chat_linking(id) {
            self.agents.hurry(id);
        }
        let is_remote = self.tab(id).is_some_and(|t| t.is_remote());
        let linked = if is_remote {
            None
        } else {
            let left = &self.chat(id)?.left;
            self.chat_source(id)
                .filter(|source| !left.contains(&source.parent))
        };
        let unclaimed = !is_remote && linked.is_none() && !self.chat_linking(id);
        let source = if is_remote {
            None
        } else {
            linked.or_else(|| {
                let view = self.chat(id).filter(|_| unclaimed)?;
                view.found.clone().or_else(|| view.source.clone())
            })
        };
        let clue = if unclaimed { self.chat_clue(id) } else { None };
        let tab = self.tabs.iter_mut().find(|tab| tab.id == id)?;
        let tool = tab.tool;
        let cli = cli::adapter(tool)?;
        let crate::workspace::Process::Open(session) = &tab.process else {
            return None;
        };
        let (remote_buf, remote_runs) = if let Some(meta) = &mut tab.remote {
            if let Some(ps) = session.remote_process_state() {
                meta.process_state = ps;
            }
            (
                Some(meta.log_buffer.clone()),
                map_remote_process(&meta.process_state),
            )
        } else {
            (None, None)
        };
        let (lines, cursor) = session.screen();
        let done = session.done();
        let age = session.started.elapsed();
        let started = now() - i64::try_from(age.as_millis()).unwrap_or(0);
        // 发行版内的 CLI 退出后终端随之结束；进程也不在本机进程表里。
        let root = if is_remote {
            None
        } else {
            session
                .root_process()
                .filter(|_| cfg!(windows) && session.wsl.is_none() && !done)
        };
        let view = tab.chat.view.as_deref_mut()?;
        let mut screen = cli.screen(&lines, cursor);
        if view.sending {
            // 刚填进输入行的编号清单看起来也像菜单。
            screen.menu = None;
            screen.confirm = None;
        }
        let at = Instant::now();
        let logged = view.snapshot.as_ref().and_then(Snapshot::last_at);
        let exited = view.begun && !view.alive;
        let turned = view.identity.judge(&screen, logged, exited, at);
        if cli.animates() || !cli.live() {
            view.keep_footer(&mut screen, cli.live());
        }
        view.begun |= screen.ready || screen.busy || screen.waiting_user();
        let booting = view.alive && view.snapshot.is_none() && view.identity.booting(at);
        let mut changed = std::mem::replace(&mut view.booting, booting) != booting;
        changed |= turned;
        changed |= view.retarget(source.clone());
        let lost = view.source.is_none()
            && view
                .asked
                .as_ref()
                .is_some_and(|asked| now() - asked.at > LOST);
        changed |= std::mem::replace(&mut view.lost, lost) != lost;
        if view.screen != screen {
            let same_menu = view
                .screen
                .menu
                .as_ref()
                .zip(screen.menu.as_ref())
                .is_some_and(|(old, new)| old.title == new.title && old.choices == new.choices);
            let same_asking = view
                .screen
                .asking
                .as_ref()
                .zip(screen.asking.as_ref())
                .is_some_and(|(old, new)| old.title == new.title && old.context == new.context);
            if view.screen.menu != screen.menu {
                view.pick = None;
            }
            if (!same_menu && !same_asking) || (screen.menu.is_none() && !screen.is_asking()) {
                view.answer = crate::find::Line::default();
            }
            view.screen = screen;
            changed = true;
        }
        if done && view.alive {
            view.alive = false;
            changed = true;
        }
        let recheck = if view.begun { RECHECK } else { HIDDEN };
        let busy = view.busy(started, hook);
        changed |= view.update_turn(busy);
        if view
            .pending
            .as_ref()
            .is_some_and(|pending| pending.since.elapsed() > UNCONFIRMED && !busy)
        {
            view.pending = None;
            changed = true;
        }
        // 本轮早已结束，插队的几句却没写进记录：不再说「等待送达」。
        let over = view.idle_since.is_some_and(|at| at.elapsed() >= STALE);
        if over && !view.inserted.is_empty() {
            view.inserted.clear();
            changed = true;
        }
        let next = view.next_queued(busy);
        if let Some(next) = next {
            self.chat_send(id, next.text, cx);
            changed = true;
        }
        if turned {
            self.chat_turned(id, cx);
            self.chat_swapped(cx);
        } else if changed && shown {
            cx.notify();
        }
        let wanted_root = self.chat_index_root(id);
        let need_index = wanted_root.is_some()
            && self.chat(id).is_some_and(|v| {
                !v.file_index_scanning && (v.file_index_root != wanted_root || v.file_index.is_none())
            });
        if need_index {
            self.chat_index_files(id, cx);
        }
        Some(Job {
            source,
            remote_buf,
            remote_runs,
            root,
            recheck,
            tool,
            clue,
        })
    }

    /// 该不该再找一次记录，以及手上有哪些证据。
    fn chat_clue(&mut self, id: u64) -> Option<locate::Clue> {
        let tab = self.tab(id)?;
        let tool = tab.tool;
        let session = tab.session().filter(|session| !session.done())?;
        let view = tab.chat.view.as_deref()?;
        let pace = if view.search.tries < SEARCH_TRIES {
            SEARCH
        } else {
            SEARCH_SLOW
        };
        if view.search.at.is_some_and(|at| at.elapsed() < pace) {
            return None;
        }
        let prompts = session.marked_lines(cli::adapter(tool)?.marks(), 6);
        let key = (
            prompts.first().cloned(),
            view.asked.as_ref().map_or(0, |asked| asked.at),
        );
        let fresh = view.search.clue.as_ref() != Some(&key);
        let since = now() - i64::try_from(session.started.elapsed().as_millis()).unwrap_or(0);
        let process = session
            .wsl
            .is_none()
            .then(|| session.root_process())
            .flatten();
        let asked = view.asked.as_ref().map(|a| (a.text.clone(), a.at));
        let left = view.left.clone();
        let since = since.max(view.left_at);
        let current = view.found.as_ref().map(|source| source.parent.clone());
        if view.search.settled && !fresh {
            return None;
        }
        let cwd = self.prefs.project(tab.project)?.path.clone();
        let root = self.agent_root(id, tool)?;
        let taken = self
            .tabs
            .iter()
            .filter(|other| other.id != id && other.tool == tool)
            .filter_map(|other| {
                let linked = self.agents.linked_source(other.id);
                linked.or(self.chat(other.id)?.found.as_ref())
            })
            .map(|source| source.parent.clone())
            .collect();
        let search = &mut self.chat_mut(id)?.search;
        search.at = Some(Instant::now());
        search.tries = if fresh { 0 } else { search.tries + 1 };
        search.settled = false;
        search.clue = Some(key);
        Some(locate::Clue {
            tool,
            root,
            cwd,
            since,
            process,
            prompts,
            asked,
            taken,
            current,
            left,
        })
    }

    fn chat_located(&mut self, id: u64, found: Option<Source>) {
        if let Some(view) = self.chat_mut(id)
            && let Some(source) = found
        {
            // 话还是写进了原来那份，说明没有换成。
            view.left.retain(|old| *old != source.parent);
            view.found = Some(source);
            view.search.settled = true;
        }
    }

    fn chat_loaded(
        &mut self,
        id: u64,
        source: Option<Source>,
        result: Option<std::io::Result<Option<Snapshot>>>,
        alive: Option<process::Runs>,
        cx: &mut Context<Self>,
    ) {
        let age = self
            .tab(id)
            .and_then(|tab| tab.session())
            .map_or(BOOT, |session| session.started.elapsed());
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        let mut changed = false;
        if let Some(runs) = alive {
            changed = view.observe(runs, age);
        }
        let mut refresh_index = false;
        // 读取期间可能已切到别的会话，旧结果作废。
        if view.source == source {
            match result {
                Some(Ok(Some(snapshot))) => {
                    view.accept(snapshot);
                    changed = true;
                    refresh_index = view
                        .file_index_at
                        .is_none_or(|at| at.elapsed() >= Duration::from_secs(30));
                }
                Some(Err(error)) if error.kind() != std::io::ErrorKind::Interrupted => {
                    // 新会话的记录要等首次提问才写下，不算出错。
                    let missing = error.kind() == std::io::ErrorKind::NotFound;
                    changed |= view.failed == missing;
                    view.failed = !missing;
                }
                _ => {}
            }
        }
        if refresh_index {
            self.chat_index_files(id, cx);
        }
        if changed && self.visible(id) {
            cx.notify();
        }
    }

    fn chat_source(&self, id: u64) -> Option<Source> {
        let source = self.agents.linked_source(id)?;
        self.agent_can_link(id, source).then(|| source.clone())
    }

    /// 会话已由 Hook 报上来，但记录还没落盘。
    fn chat_linking(&self, id: u64) -> bool {
        self.agents.pending_live_source(id).is_some()
    }

    /// 输入写进 PTY。先确认 CLI 还在前台：退回 Shell 后再写，文字会被当成命令执行。
    fn chat_send(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else { return };
        let tool = tab.tool;
        let Some(cli) = cli::adapter(tool) else {
            return;
        };
        let Some(session) = tab.session() else { return };
        if let Some(meta) = &tab.remote {
            let conn = session.remote_conn_state();
            let role = session.remote_role();
            let ps = session
                .remote_process_state()
                .unwrap_or_else(|| meta.process_state.clone());
            let allowed_conn = conn
                == Some(crate::plugins::remote_terminal::RemoteConnState::Connected)
                && role == Some(crate::plugins::remote_terminal::RemoteControlRole::Writer);
            let allowed_proc = matches!(ps.state.as_str(), "own" | "host")
                || (ps.state == "unknown" && self.chat(id).is_some_and(|v| v.begun));
            if !allowed_conn || !allowed_proc {
                let msg = if !allowed_conn {
                    self.t(
                        "远端连接未就绪或当前为只读，已保留草稿",
                        "Remote session is offline or read-only; draft kept",
                    )
                } else {
                    self.t(
                        "远端前台不是目标 CLI（可能已退回 Shell），已保留草稿",
                        "Remote foreground process is not the target CLI; draft kept",
                    )
                };
                if let Some(view) = self.chat_mut(id) {
                    view.composer.restore(text);
                    view.sending = false;
                }
                self.show(msg, cx);
                cx.notify();
                return;
            }
        }
        let owner = session.id;
        let root = if tab.is_remote() {
            None
        } else {
            session
                .root_process()
                .filter(|_| cfg!(windows) && session.wsl.is_none())
        };
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        let sent = view.snapshot.as_ref().map_or(0, |s| s.sent);
        let seen = view.identity.seen();
        let answering = view.screen.is_asking();
        view.sending = true;
        view.paused = false;
        // CLI 的命令和对提问的回答不会单独写进记录，不必等它出现。
        let shown = view.composer.compact(&text);
        let pieces = pieces(cli, &text, &view.composer.pastes(&text));
        let relink = !command(&text) && !answering;
        if relink {
            let pending = Pending {
                text: shown.clone(),
                since: Instant::now(),
                sent,
            };
            // 插进正在跑的一轮，不算新的一轮。
            if view.working {
                view.inserted.push(pending);
            } else {
                view.pending = Some(pending);
            }
            view.asked = Some(Asked {
                // 图片成了附件，不留在记下的文字里。
                text: pieces
                    .iter()
                    .filter(|piece| piece.pasted || !cli.attached(&piece.text))
                    .map(|piece| piece.text.as_str())
                    .collect(),
                shown: shown.clone(),
                at: now(),
            });
        }
        view.list.set_follow_mode(FollowMode::Tail);
        if relink && self.agents.relink(id) {
            self.sync_agent_owner();
        }
        cx.notify();
        // 换成了另一个 Node 程序也不发。
        let check = cx.background_spawn(async move {
            root.is_none_or(|root| match process::look(root, tool) {
                process::Runs::Own => true,
                runs @ process::Runs::Host(_) => seen.is_none_or(|seen| seen == runs),
                _ => false,
            })
        });
        cx.spawn(async move |this, cx| {
            let alive = check.await;
            let mut written = alive;
            for (index, piece) in pieces.iter().enumerate() {
                if index > 0 {
                    cx.background_executor().timer(PIECE).await;
                }
                // 前面几段已在输入行里，不再查有没有菜单。
                let typing = (index > 0).then_some(text.as_str());
                written = written
                    && matches!(
                        this.update(cx, |ui, _| {
                            ui.chat_session(id, owner, typing, answering).is_some_and(
                                |session| session.input(piece.bytes(cli, session.mode())),
                            )
                        }),
                        Ok(true)
                    );
            }
            if !written {
                let _ = this.update(cx, |ui, cx| ui.chat_refused(id, alive, text, cx));
                return;
            }
            cx.background_executor().timer(SUBMIT).await;
            let _ = this.update(cx, |ui, cx| {
                // 停顿期间弹出了确认，回车会直接选中当前项。
                let submitted = ui
                    .chat_session(id, owner, Some(&text), answering)
                    .is_some_and(|session| session.input(enter(session.mode())));
                if let Some(view) = ui.chat_mut(id) {
                    view.sending = false;
                    if !submitted {
                        view.pending = None;
                        view.inserted.retain(|item| item.text != shown);
                        view.asked = None;
                    } else if !answering && anew(&text) {
                        view.leave();
                    }
                }
                if !submitted {
                    ui.show(
                        ui.t(
                            "消息已填入终端但未提交，请到终端查看",
                            "The message is in the terminal but was not submitted. Check the terminal.",
                        ),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 仍是同一个终端，且没有选择菜单挡着输入。
    fn chat_session(
        &self,
        id: u64,
        owner: uuid::Uuid,
        typed: Option<&str>,
        answering: bool,
    ) -> Option<&crate::terminal::Session> {
        let tab = self.tab(id)?;
        let session = tab.session().filter(|s| s.id == owner && s.writable())?;
        let (lines, cursor) = session.screen();
        let screen = cli::adapter(tab.tool)?.screen(&lines, cursor);
        // 正在向提问输入框提交回答且文字已写入：行内输入会把该项文字替换成刚填的内容，仍需发出回车。
        if answering && typed.is_some() {
            return Some(session);
        }
        if screen.confirm.is_some() {
            return None;
        }
        // 输入行里正是刚填入的文字时，不算菜单。
        screen
            .menu
            .is_none_or(|menu| {
                typed.is_some_and(|text| menu.choices.iter().all(|c| text.contains(&c.label)))
            })
            .then_some(session)
    }

    fn chat_refused(&mut self, id: u64, alive: bool, text: String, cx: &mut Context<Self>) {
        if let Some(view) = self.chat_mut(id) {
            view.sending = false;
            view.pending = None;
            let shown = view.composer.compact(&text);
            view.inserted.retain(|item| item.text != shown);
            view.asked = None;
            view.alive &= alive;
            view.paused = true;
            view.composer.restore(text);
        }
        self.show(
            if alive {
                self.t(
                    "未发送：终端正在等待选择或已断开",
                    "Not sent: the terminal is waiting for a choice or closed",
                )
            } else {
                self.t(
                    "未发送：CLI 已退出，终端已回到 Shell",
                    "Not sent: the CLI exited and the terminal is back at the shell",
                )
            },
            cx,
        );
    }

    /// 现在能不能发消息；不能时说明原因。
    fn chat_open(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.chat(id) else {
            return false;
        };
        if !view.alive || view.screen.menu.is_some() || view.screen.is_confirming() {
            let message = if !view.alive {
                self.t("CLI 已退出，无法发送", "The CLI has exited")
            } else if view.screen.is_confirming() {
                self.t("请先确认上面的提示", "Confirm the prompt above first")
            } else {
                self.t("请先回答上面的问题", "Answer the question above first")
            };
            self.show(message, cx);
            return false;
        }
        true
    }

    /// 打开 CLI 自己的模型选择，选项会显示成卡片。
    fn chat_model(&mut self, id: u64, cx: &mut Context<Self>) {
        self.chat_setting_command(id, "/model".into(), cx);
    }

    /// 中断本轮。之后排队的先停下，由用户决定要不要继续。
    fn chat_interrupt(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        view.paused = !view.queue.is_empty();
        self.pet_smash(id, cx);
        self.chat_press(id, "escape", cx);
    }

    /// 把一个控制键原样交给 CLI。
    fn chat_press(&mut self, id: u64, key: &'static str, cx: &mut Context<Self>) {
        if let Some(session) = self.session(id)
            && self.chat(id).is_some_and(|view| view.alive)
            && let Ok(key) = gpui::Keystroke::parse(key)
            && let Some(bytes) = keys::encode(&key, session.mode())
        {
            session.input(bytes);
            cx.notify();
        }
    }

    /// 用方向键移到目标项再回车，不依赖各 CLI 是否支持数字直选。
    fn chat_choose(&mut self, id: u64, target: usize, cx: &mut Context<Self>) {
        self.chat_pick(id, target, Choosing::Answer, cx);
    }

    fn chat_pick(&mut self, id: u64, target: usize, act: Choosing, cx: &mut Context<Self>) {
        let Some(view) = self.chat(id) else { return };
        let Some(shown) = view.screen.menu.clone().filter(|_| view.alive) else {
            return;
        };
        let Some(tab) = self.tab(id) else { return };
        let Some(session) = tab.session() else { return };
        // 点击前屏幕可能已换成另一个菜单，按当前屏幕重新核对。
        let (lines, cursor) = session.screen();
        let Some(menu) = cli::adapter(tab.tool)
            .and_then(|cli| cli.screen(&lines, cursor).menu)
            .filter(|menu| menu.title == shown.title && menu.choices == shown.choices)
            .filter(|menu| target < menu.choices.len())
        else {
            self.show(
                self.t(
                    "终端内容已变化，请重新选择",
                    "The terminal changed. Choose again.",
                ),
                cx,
            );
            return;
        };
        let mode = session.mode();
        let mut keys = moves(menu.selected, target, mode);
        match act {
            Choosing::Point => {}
            Choosing::Answer if menu.choices[target].checked.is_some() => keys.push(b' '),
            Choosing::Answer if menu.choices[target].write_in == Some(WriteIn::Inline) => {}
            Choosing::Answer | Choosing::Finish => keys.extend(enter(mode)),
        }
        session.input(keys);
        if let Some(view) = self.chat_mut(id) {
            view.pick = None;
        }
        cx.notify();
    }

    /// 提交提问卡片里的手动填写内容：必要时先在终端选中该项并展开输入框，再写入正文并回车提交。
    pub(super) fn chat_submit_answer(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.chat(id).filter(|view| view.alive && !view.sending) else {
            return;
        };
        let text = view.answer.query.trim().to_owned();
        if text.is_empty() {
            self.show(self.t("请先输入回答内容", "Enter your answer first"), cx);
            return;
        }
        if view.screen.is_asking() {
            if let Some(view) = self.chat_mut(id) {
                view.answer = crate::find::Line::default();
            }
            self.chat_send(id, text, cx);
            return;
        }
        let Some((target, write_in)) = view.menu_write_in() else {
            return;
        };
        let Some(shown) = view.screen.menu.clone() else {
            return;
        };
        let Some(tab) = self.tab(id) else { return };
        let Some(session) = tab.session() else { return };
        let owner = session.id;
        let (lines, cursor) = session.screen();
        let Some(menu) = cli::adapter(tab.tool)
            .and_then(|cli| cli.screen(&lines, cursor).menu)
            .filter(|menu| menu.title == shown.title && menu.choices == shown.choices)
            .filter(|menu| target < menu.choices.len())
        else {
            self.show(
                self.t(
                    "终端内容已变化，请重新选择",
                    "The terminal changed. Choose again.",
                ),
                cx,
            );
            return;
        };
        let mode = session.mode();
        let mut open = moves(menu.selected, target, mode);
        if write_in == WriteIn::Enter {
            open.extend(enter(mode));
        }
        let opened = !open.is_empty();
        if opened && !session.input(open) {
            self.show(
                self.t(
                    "未发送：终端已断开或无法写入",
                    "Not sent: the terminal is closed or not writable",
                ),
                cx,
            );
            return;
        }
        if let Some(view) = self.chat_mut(id) {
            view.answer = crate::find::Line::default();
            view.pick = None;
            view.sending = true;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            if opened {
                cx.background_executor().timer(SUBMIT).await;
            }
            let written = matches!(
                this.update(cx, |ui, _| {
                    ui.tab(id)
                        .and_then(|tab| tab.session())
                        .filter(|s| s.id == owner && s.writable())
                        .is_some_and(|session| session.input(encode(&text, session.mode())))
                }),
                Ok(true)
            );
            if !written {
                let _ = this.update(cx, |ui, cx| {
                    if let Some(view) = ui.chat_mut(id) {
                        view.sending = false;
                        view.answer = crate::find::Line::from_text(text);
                    }
                    ui.show(
                        ui.t(
                            "未发送：终端已断开或无法写入",
                            "Not sent: the terminal is closed or not writable",
                        ),
                        cx,
                    );
                    cx.notify();
                });
                return;
            }
            cx.background_executor().timer(SUBMIT).await;
            let _ = this.update(cx, |ui, cx| {
                let submitted = ui
                    .tab(id)
                    .and_then(|tab| tab.session())
                    .filter(|s| s.id == owner && s.writable())
                    .is_some_and(|session| session.input(enter(session.mode())));
                if let Some(view) = ui.chat_mut(id) {
                    view.sending = false;
                }
                if !submitted {
                    ui.show(
                        ui.t(
                            "回答已填入终端但未提交，请到终端查看",
                            "The answer is in the terminal but was not submitted. Check the terminal.",
                        ),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn confirmed_screen(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
    ) -> Option<(crate::cli::screen::Confirm, TermMode)> {
        let view = self.chat(id)?;
        let shown = view.screen.confirm.clone().filter(|_| view.alive)?;
        let tab = self.tab(id)?;
        let session = tab.session()?;
        let (lines, cursor) = session.screen();
        let current = cli::adapter(tab.tool).and_then(|cli| cli.screen(&lines, cursor).confirm);
        if current.as_ref() != Some(&shown) {
            self.show(
                self.t(
                    "终端内容已变化，请重新确认",
                    "The terminal changed. Confirm again.",
                ),
                cx,
            );
            return None;
        }
        Some((shown, session.mode()))
    }

    pub(super) fn chat_confirm_continue(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((_, mode)) = self.confirmed_screen(id, cx) else {
            return;
        };
        if let Some(session) = self.session(id) {
            session.input(enter(mode));
            cx.notify();
        }
    }

    pub(super) fn chat_confirm_cancel(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((shown, _)) = self.confirmed_screen(id, cx) else {
            return;
        };
        if shown.cancelable {
            self.chat_press(id, "escape", cx);
        }
    }

    /// 从手动填写状态返回选项列表，或取消纯自由问答。
    pub(super) fn chat_asking_back(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(back) = self
            .chat(id)
            .filter(|view| view.alive)
            .and_then(|view| view.screen.asking.as_ref().map(|asking| asking.back))
        else {
            return;
        };
        let key = match back {
            Back::Escape | Back::Cancel => "escape",
            Back::Move(true) => "up",
            Back::Move(false) => "down",
        };
        self.chat_press(id, key, cx);
    }

    /// 多选题全部勾好后提交。停在「自己填写」上时回车会打开填写框，先移开。
    fn chat_finish(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(menu) = self.chat(id).and_then(|view| view.screen.menu.as_ref()) else {
            return;
        };
        let boxed = |i: &usize| menu.choices[*i].checked.is_some();
        let target = Some(menu.selected)
            .filter(boxed)
            .or_else(|| (0..menu.choices.len()).find(boxed));
        if let Some(target) = target {
            self.chat_pick(id, target, Choosing::Finish, cx);
        }
    }

    /// 模型面板里的思考强度，用左右键调。
    fn chat_level(&mut self, id: u64, target: usize, cx: &mut Context<Self>) {
        let Some((from, count)) = self
            .chat(id)
            .and_then(|view| view.screen.menu.as_ref())
            .map(|menu| (menu.level, menu.levels.len()))
        else {
            return;
        };
        if target < count {
            let key = if target > from { "right" } else { "left" };
            for _ in 0..from.abs_diff(target) {
                self.chat_press(id, key, cx);
            }
        }
    }

    fn chat_fold(&mut self, id: u64, row: usize, fold: Fold, key: u64, open: bool) {
        if let Some(view) = self.chat_mut(id) {
            view.folds.insert((fold, key), open);
            view.list.pause_following_tail();
            view.list.remeasure_items(row..row + 1);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choosing {
    /// 只移过去，不确认。
    Point,
    /// 选定；多选题里是勾选或取消。
    Answer,
    Finish,
}

/// 正文按粘贴写入，不带提交键。没有协商括号粘贴时，换行用 Ctrl+J，免得逐行提交。
fn encode(text: &str, mode: TermMode) -> Vec<u8> {
    let mut bytes = keys::paste(text, mode);
    if !mode.contains(TermMode::BRACKETED_PASTE) {
        for byte in &mut bytes {
            if *byte == b'\r' {
                *byte = b'\n';
            }
        }
    }
    bytes
}

/// 一次写入的内容。
struct Piece {
    text: String,
    /// 贴上来的，不是用户手写的。
    pasted: bool,
}

impl Piece {
    fn bytes(&self, cli: &dyn cli::Cli, mode: TermMode) -> Vec<u8> {
        if self.pasted || !cli.marks_pastes() || command(&self.text) {
            return typed(&self.text, mode);
        }
        let small = chunks(&self.text).into_iter();
        small.flat_map(|text| encode(text, mode)).collect()
    }
}

/// 一条消息分几次写入。`pastes` 是其中贴上来的几段，各自单独一次。
fn pieces(cli: &dyn cli::Cli, text: &str, pastes: &[Range<usize>]) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut at = 0;
    let written = |out: &mut Vec<Piece>, range: Range<usize>| {
        let parts = cli.pieces(&text[range]).into_iter();
        out.extend(parts.filter(|part| !part.is_empty()).map(|part| Piece {
            text: part.to_owned(),
            pasted: false,
        }));
    };
    for range in pastes {
        written(&mut out, at..range.start);
        out.push(Piece {
            text: text[range.clone()].to_owned(),
            pasted: true,
        });
        at = range.end;
    }
    written(&mut out, at..text.len());
    // 输入行里第一个字是「!」时，CLI 会把整句当成命令执行。
    if let Some(first) = out.first_mut()
        && first.pasted
        && first.text.trim_start().starts_with('!')
    {
        first.text.insert(0, ' ');
    }
    out
}

/// 拆成不会被 CLI 当成粘贴的小段：每段不超过三行、四百字。
fn chunks(text: &str) -> Vec<&str> {
    const BREAKS: usize = 2;
    const CHARS: usize = 400;
    let mut out = Vec::new();
    let (mut from, mut breaks, mut chars) = (0, 0, 0);
    for (at, c) in text.char_indices() {
        if chars == CHARS || (c == '\n' && breaks == BREAKS) {
            out.push(&text[from..at]);
            (from, breaks, chars) = (at, 0, 0);
        }
        chars += 1;
        breaks += usize::from(c == '\n');
    }
    out.push(&text[from..]);
    out
}

/// `/compact` 这类交给 CLI 的命令。路径里还有别的斜杠，不算。
fn command(text: &str) -> bool {
    text.trim().strip_prefix('/').is_some_and(|rest| {
        let name = rest.split(' ').next().unwrap_or_default();
        !name.is_empty()
            && !rest.contains('\n')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
    })
}

/// 执行后 CLI 换到一个空的新会话。
fn anew(text: &str) -> bool {
    matches!(text.trim(), "/clear" | "/new" | "/reset")
}

/// 单独的命令按逐字输入写入，CLI 会先弹出命令列表再执行；带参数的和其余内容按粘贴写入。
fn typed(text: &str, mode: TermMode) -> Vec<u8> {
    if command(text) && !text.trim().contains(' ') {
        text.trim().as_bytes().to_vec()
    } else {
        encode(text, mode)
    }
}

fn moves(from: usize, to: usize, mode: TermMode) -> Vec<u8> {
    let key = gpui::Keystroke {
        key: if to > from { "down" } else { "up" }.into(),
        ..Default::default()
    };
    keys::encode(&key, mode)
        .unwrap_or_default()
        .repeat(from.abs_diff(to))
}

/// CLI 要求全部按键转义时，回车也要跟着变。
fn enter(mode: TermMode) -> Vec<u8> {
    let key = gpui::Keystroke {
        key: "enter".into(),
        ..Default::default()
    };
    keys::encode(&key, mode).unwrap_or_else(|| b"\r".to_vec())
}

#[cfg(test)]
mod tests;
