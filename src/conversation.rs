//! 对话视图：把正在运行的 Claude Code / Codex / Antigravity CLI 终端换一种方式显示和输入。
//! 由声明 `terminal.conversation.v1` 的插件开启。内容来自本机原生记录，输入写回同一个 PTY，
//! 不另起进程，也不把会话内容交给插件。
mod catalog;
mod composer;
mod dial;
mod feed;
mod identity;
mod locate;
mod message;
mod pet;
mod process;
mod rail;
mod recall;
mod record;
mod screen;
mod steps;
mod timeline;
mod view;

use crate::{
    keys, model::Tool, plugins::capabilities::CONVERSATION, settings::Event, subagents::Source,
    workspace::Workspace,
};
use alacritty_terminal::term::TermMode;
use composer::Composer;
use feed::{Feed, Snapshot};
use gpui::{AppContext, Context, FollowMode, ListAlignment, ListState, ScrollHandle, px};
use record::Progress;
use regex::Regex;
use screen::Screen;
use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    rc::Rc,
    sync::{Arc, LazyLock},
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
/// 本地命令可能不写记录，等这么久就不再显示「发送中」。
const UNCONFIRMED: Duration = Duration::from_secs(20);

/// 输入框里的图片，写成双引号里的完整路径。
static PICTURE: LazyLock<Regex> = LazyLock::new(|| {
    screen::re(r#"(?i)"(?:/|\\\\|[a-z]:[\\/])[^"\n]*\.(?:png|jpe?g|gif|webp|bmp)""#)
});

/// 每个终端标签一份，随标签释放。
#[derive(Default)]
pub(crate) struct Chat {
    /// 用户对这个标签的选择；没选过时跟随插件设置。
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

struct Queued {
    id: u64,
    text: String,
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
    footer: (Option<screen::Engine>, Option<u8>),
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
    sending: bool,
    queue: VecDeque<Queued>,
    paused: bool,
    next: u64,
    pick: Option<usize>,
    /// 刻度上悬停的那一轮；有值时浮出清单。
    rail: Option<usize>,
    rail_scroll: ScrollHandle,
    /// 任务清单是否展开、「+」菜单是否打开。
    dock: bool,
    adding: bool,
    /// 模型与思考强度的面板。
    dial: dial::Dial,
    pet: pet::Pet,
    /// 对话区的宽度，内容栏跟着变宽。
    width: Rc<Cell<f32>>,
}

/// 一次后台读取需要的输入。
struct Job {
    source: Option<Source>,
    root: Option<u32>,
    /// 多久核对一次 CLI 进程。
    recheck: Duration,
    tool: Tool,
    clue: Option<locate::Clue>,
}

/// 能可靠对应到原生记录的 CLI。
fn supported(tool: Tool) -> bool {
    matches!(tool, Tool::Claude | Tool::Codex | Tool::Agy)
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
            sending: false,
            queue: VecDeque::new(),
            paused: false,
            next: 0,
            pick: None,
            rail: None,
            rail_scroll: ScrollHandle::new(),
            dock: false,
            adding: false,
            dial: dial::Dial::default(),
            pet: pet::Pet::default(),
            width: Rc::default(),
        }
    }

    /// Codex 换到 Max、Ultra 时，用约两秒的动画盖住状态行。读不到时沿用上一次的。
    fn keep_footer(&mut self, screen: &mut Screen) {
        if screen.menu.is_some() {
            return;
        }
        let (engine, context) = &mut self.footer;
        if let Some(shown) = &screen.engine {
            self.dial.caught_up(shown);
            *engine = screen.engine.clone();
        } else {
            screen.engine.clone_from(engine);
        }
        *context = screen.context.or(*context);
        screen.context = *context;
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
        self.failed = false;
        self.snapshot = Some(next);
    }

    /// 记录、屏幕与 Hook 三处线索合成一个结论。
    fn busy(&self, started: i64, hook: Option<Event>) -> bool {
        if !self.alive || self.screen.menu.is_some() || self.screen.asking || self.screen.idle {
            return false;
        }
        if self.screen.busy || self.screen.compacting {
            return true;
        }
        let Some(snapshot) = &self.snapshot else {
            return matches!(hook, Some(Event::Running));
        };
        // 续聊时旧记录可能停在半轮，只认本次启动之后写下的。
        snapshot.progress != Progress::Idle
            && snapshot.last_at().is_some_and(|at| at >= started)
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
        }
        self.idle_since = (!busy).then(Instant::now);
        self.turn = busy.then(now);
        let rows = self.list.item_count();
        self.list.remeasure_items(rows.saturating_sub(1)..rows);
        true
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
                        record::Body::Prompt {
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
    fn chat_plugin(&self) -> Option<&crate::plugins::Item> {
        self.plugins
            .items
            .iter()
            .find(|item| item.active() && item.manifest.requires.iter().any(|c| c == CONVERSATION))
    }

    fn chat_setting(&self, key: &str) -> bool {
        self.chat_plugin().is_some_and(|item| {
            item.values
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .or_else(|| {
                    let settings = &item.manifest.contributes.settings;
                    settings.iter().find(|s| s.key == key)?.default.as_bool()
                })
                == Some(true)
        })
    }

    pub(crate) fn chat_available(&self, id: u64) -> bool {
        self.chat_plugin().is_some()
            && self.tab(id).is_some_and(|tab| {
                supported(tab.tool) && !tab.is_plugin() && tab.session().is_some()
            })
    }

    /// 没手动切换过的终端一律按插件设置，不看装没装 Hook、会话找没找到。
    /// 终端里跑的不是这个 CLI 时例外，无论怎么切换过都只显示终端。
    pub(crate) fn chat_shown(&self, id: u64) -> bool {
        self.chat_available(id)
            && !self.chat(id).is_some_and(|view| view.identity.stray())
            && self
                .tab(id)
                .and_then(|tab| tab.chat.shown)
                .unwrap_or_else(|| self.chat_setting("startInChat"))
    }

    /// 即将显示对话：终端还在创建，或插件登记还没读完。先按对话的底色等一下，不闪出终端。
    pub(crate) fn chat_opening(&self, tab: &crate::workspace::Tab) -> bool {
        use crate::workspace::Process;
        if !supported(tab.tool) || tab.is_plugin() || tab.chat.shown == Some(false) {
            return false;
        }
        match tab.process {
            Process::Starting => self.plugins.loading() || self.chat_setting("startInChat"),
            Process::Open(_) => self.plugins.loading(),
            _ => false,
        }
    }

    fn chat(&self, id: u64) -> Option<&View> {
        self.tab(id)?.chat.view.as_deref()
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
        cx.notify();
    }

    /// 插件命令的入口：命令面板、终端右键菜单与插件菜单共用。
    pub(crate) fn toggle_chat(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current().and_then(|group| group.focus) else {
            self.show(self.t("请先打开一个终端", "Open a terminal first"), cx);
            return;
        };
        self.show_chat(id, !self.chat_shown(id), cx);
    }

    /// 渲染前调用：为要显示的标签建立视图，插件停用后立即收回。
    pub(crate) fn sync_chats(&mut self, cx: &mut Context<Self>) {
        let enabled = self.chat_plugin().is_some();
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
        }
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
                if feed.as_ref().map(Feed::source) != job.source.as_ref() {
                    feed = job.source.clone().map(Feed::new);
                }
                let root = job
                    .root
                    .filter(|_| checked.is_none_or(|at| at.elapsed() >= job.recheck));
                let token = life.clone();
                let mut work = feed.take();
                let looked = job.clue.is_some();
                let (back, result, alive, found) = cx
                    .background_executor()
                    .spawn(async move {
                        let alive = root.map(|root| process::look(root, job.tool));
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
                let source = feed.as_ref().map(|feed| feed.source().clone());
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
                            view.working || view.sending || view.pending.is_some()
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
        // CLI 退出后关联随之失效，已显示的内容留着看；换了会话（/clear 等）才清空。
        let left = &self.chat(id)?.left;
        let linked = self
            .chat_source(id)
            .filter(|source| !left.contains(&source.parent));
        let unclaimed = linked.is_none() && !self.chat_linking(id);
        let source = linked.or_else(|| {
            let view = self.chat(id).filter(|_| unclaimed)?;
            view.found.clone().or_else(|| view.source.clone())
        });
        let clue = if unclaimed { self.chat_clue(id) } else { None };
        let tab = self.tabs.iter_mut().find(|tab| tab.id == id)?;
        let tool = tab.tool;
        let crate::workspace::Process::Open(session) = &tab.process else {
            return None;
        };
        let (lines, cursor) = session.screen();
        let done = session.done();
        let age = session.started.elapsed();
        let started = now() - i64::try_from(age.as_millis()).unwrap_or(0);
        // 发行版内的 CLI 退出后终端随之结束；进程也不在本机进程表里。
        let root = session
            .root_process()
            .filter(|_| cfg!(windows) && session.wsl.is_none() && !done);
        let view = tab.chat.view.as_deref_mut()?;
        let mut screen = screen::read(tool, &lines, cursor);
        if view.sending {
            // 刚填进输入行的编号清单看起来也像菜单。
            screen.menu = None;
        }
        let at = Instant::now();
        let logged = view.snapshot.as_ref().and_then(Snapshot::last_at);
        let exited = view.begun && !view.alive;
        let turned = view.identity.judge(&screen, logged, exited, at);
        if tool == Tool::Codex {
            view.keep_footer(&mut screen);
        }
        view.begun |= screen.ready || screen.busy || screen.asking || screen.menu.is_some();
        let booting = view.alive && view.snapshot.is_none() && view.identity.booting(at);
        let mut changed = std::mem::replace(&mut view.booting, booting) != booting;
        changed |= turned;
        changed |= view.retarget(source.clone());
        let lost = view.source.is_none()
            && unclaimed
            && view
                .asked
                .as_ref()
                .is_some_and(|asked| now() - asked.at > LOST);
        changed |= std::mem::replace(&mut view.lost, lost) != lost;
        if view.screen != screen {
            if view.screen.menu != screen.menu {
                view.pick = None;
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
        let next = (view.alive
            && !view.identity.stray()
            && !busy
            && !view.booting
            && !view.paused
            && !view.sending
            && view.pending.is_none()
            && view.screen.menu.is_none()
            && view.idle_since.is_none_or(|at| at.elapsed() >= SETTLED))
        .then(|| view.queue.pop_front())
        .flatten();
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
        Some(Job {
            source,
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
        let session = tab
            .session()
            .filter(|session| session.wsl.is_none() && !session.done())?;
        let view = tab.chat.view.as_deref()?;
        let pace = if view.search.tries < SEARCH_TRIES {
            SEARCH
        } else {
            SEARCH_SLOW
        };
        if view.search.at.is_some_and(|at| at.elapsed() < pace) {
            return None;
        }
        let marks: &[char] = match tool {
            Tool::Codex => &['›'],
            Tool::Agy => &['>'],
            _ => &['❯', '>'],
        };
        let prompts = session.marked_lines(marks, 6);
        let key = (
            prompts.first().cloned(),
            view.asked.as_ref().map_or(0, |asked| asked.at),
        );
        let fresh = view.search.clue.as_ref() != Some(&key);
        let since = now() - i64::try_from(session.started.elapsed().as_millis()).unwrap_or(0);
        let process = session.root_process();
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
        // 读取期间可能已切到别的会话，旧结果作废。
        if view.source == source {
            match result {
                Some(Ok(Some(snapshot))) => {
                    view.accept(snapshot);
                    changed = true;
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
        let Some(session) = tab.session() else { return };
        let owner = session.id;
        let root = session
            .root_process()
            .filter(|_| cfg!(windows) && session.wsl.is_none());
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        let sent = view.snapshot.as_ref().map_or(0, |s| s.sent);
        let seen = view.identity.seen();
        view.sending = true;
        view.paused = false;
        // CLI 的命令和对提问的回答不会单独写进记录，不必等它出现。
        if !command(&text) && !view.screen.asking {
            let shown = view.composer.compact(&text);
            view.pending = Some(Pending {
                text: shown.clone(),
                since: Instant::now(),
                sent,
            });
            view.asked = Some(Asked {
                // 图片成了附件，不留在记下的文字里。
                text: pieces(tool, &text)
                    .into_iter()
                    .filter(|piece| !picture(piece))
                    .collect(),
                shown,
                at: now(),
            });
        }
        view.list.set_follow_mode(FollowMode::Tail);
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
            for (index, piece) in pieces(tool, &text).into_iter().enumerate() {
                if index > 0 {
                    cx.background_executor().timer(PIECE).await;
                }
                // 前面几段已在输入行里，不再查有没有菜单。
                let typing = (index > 0).then_some(text.as_str());
                written = written
                    && matches!(
                        this.update(cx, |ui, _| {
                            ui.chat_session(id, owner, typing).is_some_and(|session| {
                                session.input(typed(piece, session.mode()))
                            })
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
                let submitted = ui.chat_session(id, owner, Some(&text)).is_some_and(|session| {
                    session.input(enter(session.mode()))
                });
                if let Some(view) = ui.chat_mut(id) {
                    view.sending = false;
                    if !submitted {
                        view.pending = None;
                        view.asked = None;
                    } else if anew(&text) {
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
    ) -> Option<&crate::terminal::Session> {
        let tab = self.tab(id)?;
        let session = tab.session().filter(|s| s.id == owner && s.writable())?;
        let (lines, cursor) = session.screen();
        let menu = screen::read(tab.tool, &lines, cursor).menu;
        // 输入行里正是刚填入的文字时，不算菜单。
        menu.is_none_or(|menu| {
            typed.is_some_and(|text| menu.choices.iter().all(|c| text.contains(&c.label)))
        })
        .then_some(session)
    }

    fn chat_refused(&mut self, id: u64, alive: bool, text: String, cx: &mut Context<Self>) {
        if let Some(view) = self.chat_mut(id) {
            view.sending = false;
            view.pending = None;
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

    fn chat_submit(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.chat(id).is_none_or(|view| view.composer.blank()) || !self.chat_open(id, cx) {
            return;
        }
        if let Some(view) = self.chat_mut(id) {
            let text = view.composer.take();
            self.chat_deliver(id, text, cx);
        }
    }

    /// 现在能不能发消息；不能时说明原因。
    fn chat_open(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(view) = self.chat(id) else {
            return false;
        };
        if view.screen.menu.is_some() || !view.alive {
            let message = if view.alive {
                self.t("请先回答上面的问题", "Answer the question above first")
            } else {
                self.t("CLI 已退出，无法发送", "The CLI has exited")
            };
            self.show(message, cx);
            return false;
        }
        true
    }

    /// 马上发，或在工作途中排队。
    fn chat_deliver(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
        if !self.chat_open(id, cx) {
            return;
        }
        let queueing = self.chat_setting("queueWhileBusy");
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        // 停下的排队不挡新消息：先发这一条，之后的照常接着发。
        let waiting = !view.paused && !view.queue.is_empty();
        // 正在回答提问时不排队，否则它会一直等下去。
        let asking = view.screen.asking && !view.sending;
        if !asking && (view.booting || view.sending || waiting || (view.working && queueing)) {
            view.next += 1;
            let id = view.next;
            view.queue.push_back(Queued { id, text });
            cx.notify();
        } else {
            self.chat_send(id, text, cx);
        }
    }

    /// 打开 CLI 自己的模型选择，选项会显示成卡片。
    fn chat_model(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.chat(id) else { return };
        if view.booting || view.working || view.sending {
            self.show(
                if view.booting {
                    self.t("等 CLI 准备好后才能切换", "Switch once the CLI is ready")
                } else {
                    self.t(
                        "本轮结束后才能切换模型",
                        "Switch models after this turn ends",
                    )
                },
                cx,
            );
        } else if self.chat_open(id, cx) {
            self.chat_send(id, "/model".into(), cx);
        }
    }

    /// 排队中的一条：立即发出、移回输入框或取消。
    fn chat_queued(&mut self, id: u64, item: u64, act: QueueAction, cx: &mut Context<Self>) {
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        if act == QueueAction::Send && (view.sending || view.screen.menu.is_some()) {
            return;
        }
        let Some(index) = view.queue.iter().position(|q| q.id == item) else {
            return;
        };
        let Some(queued) = view.queue.remove(index) else {
            return;
        };
        match act {
            QueueAction::Send => self.chat_send(id, queued.text, cx),
            QueueAction::Edit => view.composer.restore(queued.text),
            QueueAction::Cancel => {}
        }
        cx.notify();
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
        let Some(menu) = screen::read(tab.tool, &lines, cursor)
            .menu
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
            Choosing::Answer | Choosing::Finish => keys.extend(enter(mode)),
        }
        session.input(keys);
        if let Some(view) = self.chat_mut(id) {
            view.pick = None;
        }
        cx.notify();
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueueAction {
    Send,
    Edit,
    Cancel,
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

/// Antigravity CLI 只在一次粘贴正好是一个图片路径时才当成附件，图片要与文字分开写入。
fn pieces(tool: Tool, text: &str) -> Vec<&str> {
    if tool != Tool::Agy {
        return vec![text];
    }
    let mut out = Vec::new();
    let mut from = 0;
    for found in PICTURE.find_iter(text) {
        out.extend([&text[from..found.start()], found.as_str()]);
        from = found.end();
    }
    out.push(&text[from..]);
    if out.len() > 1 {
        out.retain(|piece| !piece.trim().is_empty());
    }
    out
}

fn picture(piece: &str) -> bool {
    PICTURE.find(piece).is_some_and(|m| m.len() == piece.len())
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
