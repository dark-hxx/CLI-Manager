//! 认清终端里跑的是不是标签写的那个 CLI。退出后可以在同一个终端里改跑别的程序，
//! 那时不能再显示对话：画面读不懂，话还会打进别的程序。
//!
//! 证据有三种：进程名、CLI 自己画的输入行与状态行、属于它的会话记录。都没有时先等一等再下结论。
use super::{BOOT, now, process::Runs, supported};
use crate::{
    cli::screen::Screen,
    model::{Language, Tool},
    workspace::Workspace,
};
use gpui::Context;
use std::time::{Duration, Instant};

/// 由 Node 等承载的程序，等它画出认得的界面，最多这么久。
const PATIENCE: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Identity {
    known: bool,
    /// 当前这个进程画出过界面。
    drawn: bool,
    /// 最近一次看到的进程，退出后清空。
    seen: Option<Runs>,
    /// 上一个进程离开的毫秒时间，更早的画面与记录不算证据。
    since: i64,
    /// 从什么时候开始认不出、等它画出界面。
    doubt: Option<Instant>,
    boot: Option<Instant>,
    other: Option<Tool>,
    stray: bool,
    /// 上次告诉界面的结论。
    told: bool,
}

impl Identity {
    /// 认定不是，直到重新认出来为止。
    pub(super) fn stray(&self) -> bool {
        self.stray
    }

    /// 明确是另一个 CLI。
    pub(super) fn other(&self) -> Option<Tool> {
        self.other
    }

    pub(super) fn seen(&self) -> Option<Runs> {
        self.seen
    }

    fn forget(&mut self) {
        *self = Self {
            since: now(),
            stray: self.stray,
            told: self.told,
            ..Self::default()
        };
    }

    /// 记下进程表里看到的。
    pub(super) fn process(&mut self, runs: Runs) {
        let next = (runs != Runs::Nothing).then_some(runs);
        // Node 先启动、再由它启动同名程序，不算换了进程。
        let grown = runs == Runs::Own && matches!(self.seen, Some(Runs::Host(_)));
        if self.seen != next && !grown {
            if self.seen.is_some() {
                self.forget();
            }
            self.doubt = None;
            self.boot = None;
        }
        self.seen = next;
        self.known |= runs == Runs::Own;
        self.other = match runs {
            Runs::Other(tool) => Some(tool),
            _ => None,
        };
        self.stray |= self.other.is_some();
    }

    /// 结合画面与记录下结论。`logged` 是会话记录最后一条的时间，`exited` 表示它运行过、已经退出。
    /// 返回结论有没有变。
    pub(super) fn judge(
        &mut self,
        screen: &Screen,
        logged: Option<i64>,
        exited: bool,
        at: Instant,
    ) -> bool {
        let first = self.since == 0;
        self.known |= screen.known
            || (first && screen.signed)
            || logged.is_some_and(|logged| logged >= self.since);
        let quiet = screen.menu.is_none() && !screen.busy && !screen.asking;
        self.drawn |= screen.known || !quiet;
        if self.other.is_some() {
            self.stray = true;
        } else if self.known {
            self.stray = false;
            self.doubt = None;
        } else if exited || !quiet {
            self.doubt = None;
        } else {
            let patience = match self.seen {
                Some(Runs::Host(_)) => PATIENCE,
                _ => BOOT,
            };
            let since = *self.doubt.get_or_insert(at);
            self.stray |= at.duration_since(since) >= patience;
        }
        std::mem::replace(&mut self.told, self.stray) != self.stray
    }

    /// 还在等 CLI 画出界面，此时发出的消息先排队。
    pub(super) fn booting(&mut self, at: Instant) -> bool {
        let since = *self.boot.get_or_insert(at);
        !self.drawn && !self.stray && at.duration_since(since) < BOOT
    }
}

impl Workspace {
    /// 标题栏上要不要有「对话 / 终端」。不支持的 CLI 也有，只是「对话」点不了，并说明原因。
    pub(crate) fn chat_offered(&self, id: u64) -> bool {
        self.chat_plugin().is_some()
            && self.tab(id).is_some_and(|tab| {
                Tool::CLIS.contains(&tab.tool) && !tab.is_plugin() && tab.session().is_some()
            })
    }

    /// 这个终端现在为什么不能显示对话；可以时返回 None。
    pub(crate) fn chat_barrier(&self, id: u64) -> Option<String> {
        let tab = self.tab(id)?;
        let name = tab.tool.label();
        if !supported(tab.tool) || tab.is_plugin() {
            return Some(if Tool::CLIS.contains(&tab.tool) {
                match self.lang() {
                    Language::Chinese => format!(
                        "{name} 暂不支持对话模式，目前支持 Claude Code、Codex 与 Antigravity CLI"
                    ),
                    Language::English => format!(
                        "{name} has no chat view yet. It works with Claude Code, Codex and Antigravity CLI"
                    ),
                }
            } else {
                self.t(
                    "对话模式只用于 Claude Code、Codex 与 Antigravity CLI，请用它们新开一个终端",
                    "The chat view works with Claude Code, Codex and Antigravity CLI. Open a terminal with one of them",
                )
                .into()
            });
        }
        let who = &tab.chat.view.as_deref()?.identity;
        if !who.stray() {
            return None;
        }
        Some(match (who.other(), self.lang()) {
            (Some(other), Language::Chinese) if supported(other) => format!(
                "这个终端按 {name} 打开，现在运行的是 {0}。要用对话模式，请新开一个 {0} 终端",
                other.label()
            ),
            (Some(other), Language::English) if supported(other) => format!(
                "This terminal was opened for {name} but runs {0}. Open a {0} terminal to chat with it",
                other.label()
            ),
            (Some(other), Language::Chinese) => {
                format!("这个终端现在运行的是 {}，暂不支持对话模式", other.label())
            }
            (Some(other), Language::English) => {
                format!(
                    "This terminal now runs {}, which has no chat view",
                    other.label()
                )
            }
            (None, Language::Chinese) => {
                format!("没有识别到 {name}，先用终端显示。识别到后会恢复对话")
            }
            (None, Language::English) => format!(
                "{name} was not recognized here, so the terminal is shown. Chat returns once it is"
            ),
        })
    }

    /// 自动改用终端之后，用户已经在终端里输入：认出 CLI 后也不再抢着切回对话。
    pub(crate) fn chat_yield(&mut self, id: u64) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
            && let Some(view) = &tab.chat.view
            && view.identity.stray()
        {
            tab.chat.shown = Some(false);
        }
    }

    /// 结论变了：说明为什么改用终端，或告诉用户又能用对话了。
    pub(super) fn chat_turned(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((name, picked)) = self
            .tab(id)
            .filter(|_| self.visible(id))
            .map(|tab| (tab.tool.label(), tab.chat.shown))
        else {
            return;
        };
        let wanted = picked.unwrap_or_else(|| self.chat_setting("startInChat"));
        match self.chat_barrier(id) {
            Some(reason) if wanted => self.show(reason, cx),
            None if !wanted => self.show(
                match self.lang() {
                    Language::Chinese => format!("已识别到 {name}，可以切到对话"),
                    Language::English => format!("{name} recognized. Chat is available"),
                },
                cx,
            ),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Clock(Instant, u64);

    impl Clock {
        fn after(&mut self, secs: u64) -> Instant {
            self.1 += secs;
            self.0 + Duration::from_secs(self.1)
        }
    }

    fn drawn() -> Screen {
        Screen {
            known: true,
            ready: true,
            ..Screen::default()
        }
    }

    #[test]
    fn the_named_cli_is_trusted_however_slowly_it_draws() {
        let mut clock = Clock(Instant::now(), 0);
        let mut who = Identity::default();
        let blank = Screen::default();
        assert!(!who.judge(&blank, None, false, clock.after(0)));
        assert!(who.booting(clock.after(1)));
        who.process(Runs::Own);
        assert!(!who.judge(&blank, None, false, clock.after(300)) && !who.stray());
        // 登录画面停多久都不算认错，消息也不再干等。
        assert!(who.booting(clock.after(0)) && !who.booting(clock.after(40)));
        who.judge(&drawn(), None, false, clock.after(1));
        assert!(!who.booting(clock.after(0)));
    }

    #[test]
    fn another_program_in_the_same_terminal_is_noticed() {
        let mut clock = Clock(Instant::now(), 0);
        let mut who = Identity::default();
        let blank = Screen::default();
        who.process(Runs::Host(7));
        who.judge(&drawn(), None, false, clock.after(1));
        who.process(Runs::Own);
        assert!(!who.judge(&blank, None, false, clock.after(60)) && !who.stray());
        // 退出后留着已有的对话，不算认错。
        who.process(Runs::Nothing);
        assert!(!who.judge(&blank, None, true, clock.after(60)) && !who.stray());
        // 换成一个 Node 程序：上次的画面不作数，等一会儿仍认不出就下结论。
        who.process(Runs::Host(9));
        let signed = Screen {
            signed: true,
            ..Screen::default()
        };
        assert!(!who.judge(&signed, Some(1), false, clock.after(1)));
        assert!(who.booting(clock.after(0)));
        assert!(who.judge(&signed, Some(1), false, clock.after(16)) && who.stray());
        assert!(!who.booting(clock.after(0)));
        // 它退出后也不急着恢复，直到真的认出来。
        who.process(Runs::Nothing);
        assert!(!who.judge(&blank, None, false, clock.after(1)) && who.stray());
        who.process(Runs::Own);
        assert!(who.judge(&blank, None, false, clock.after(1)) && !who.stray());
        // 直接换成另一个 CLI，马上就知道。
        who.process(Runs::Other(Tool::Grok));
        assert!(who.stray() && who.other() == Some(Tool::Grok));
        assert!(who.judge(&blank, None, false, clock.after(1)));
        assert!(!who.judge(&blank, None, false, clock.after(1)));
    }

    #[test]
    fn a_program_that_never_starts_is_given_up_on() {
        let mut clock = Clock(Instant::now(), 0);
        let mut who = Identity::default();
        let blank = Screen::default();
        assert!(!who.judge(&blank, None, false, clock.after(0)));
        assert!(!who.judge(&blank, None, false, clock.after(20)));
        // 有菜单要回答时不催。
        let menu = Screen {
            busy: true,
            ..Screen::default()
        };
        assert!(!who.judge(&menu, None, false, clock.after(60)));
        assert!(!who.judge(&blank, None, false, clock.after(1)));
        assert!(who.judge(&blank, None, false, clock.after(31)) && who.stray());
        assert!(who.judge(&drawn(), None, false, clock.after(1)) && !who.stray());
    }
}
