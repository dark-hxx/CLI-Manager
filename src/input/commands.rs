use crate::{find::Line, style::*, templates::Key, workspace::Workspace};
use gpui::{
    ClipboardItem, Context, Div, KeyDownEvent, MouseButton, ScrollStrategy,
    UniformListScrollHandle, div, prelude::*, px, rgb, rgba, uniform_list,
};

#[derive(Clone)]
enum Action {
    New,
    History,
    Split(u64, bool),
    Merge(u64),
    Theme,
    Chat(u64),
    Project(u64),
    Template(u64, Key),
    Plugin(crate::plugins::Shortcut),
}

struct Item {
    action: Action,
    category: &'static str,
    icon: &'static str,
    title: String,
    detail: String,
}

#[derive(Default)]
pub(crate) struct Commands {
    line: Line,
    items: Vec<Item>,
    matches: Vec<(usize, usize)>, // 项目索引、包含分类标题的列表行号
    rows: Vec<ResultRow>,
    index: usize,
    scroll: UniformListScrollHandle,
}

enum ResultRow {
    Section(&'static str),
    Choice(usize),
}

fn fuzzy(value: &str, query: &str) -> bool {
    let mut chars = value.chars().flat_map(char::to_lowercase);
    query.chars().all(|c| chars.any(|next| next == c))
}

impl Commands {
    fn filter(&mut self) {
        let query = self.line.query.trim().to_lowercase();
        self.matches.clear();
        self.rows.clear();
        let mut category = None;
        for (i, item) in self.items.iter().enumerate() {
            if !fuzzy(&item.title, &query) && !fuzzy(&item.detail, &query) {
                continue;
            }
            if category != Some(item.category) {
                self.rows.push(ResultRow::Section(item.category));
                category = Some(item.category);
            }
            self.rows.push(ResultRow::Choice(self.matches.len()));
            self.matches.push((i, self.rows.len() - 1));
        }
        self.index = 0;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    fn row_view(&self, pos: usize, p: Theme, cx: &Context<Workspace>) -> Div {
        let i = match self.rows[pos] {
            ResultRow::Section(title) => {
                return row()
                    .w_full()
                    .h(px(34.))
                    .px(px(9.))
                    .bg(rgb(p.rail))
                    .rounded_md()
                    .child(text(title, 11., p.sub));
            }
            ResultRow::Choice(i) => i,
        };
        let item = &self.items[self.matches[i].0];
        let selected = self.index == i;
        let action = item.action.clone();
        let ink = if selected { p.accent } else { p.sub };
        let glyph = if matches!(action, Action::Plugin(_)) {
            p.home(item.icon, 15., ink)
        } else {
            icon(item.icon, 15., ink)
        };
        col().w_full().h(px(34.)).child(
            row()
                .id(("command-row", i))
                .w_full()
                .h(px(34.))
                .rounded_md()
                .cursor_pointer()
                .px(px(10.))
                .gap(px(9.))
                .when(selected, |el| el.bg(rgb(p.active)))
                .child(glyph)
                .child(text(&item.title, 13., p.text).flex_1().min_w_0().truncate())
                .child(text(&item.detail, 11., p.muted).max_w(px(224.)).truncate())
                .on_mouse_move(cx.listener(move |ui, _, _, cx| {
                    if let Some(commands) = &mut ui.commands
                        && commands.index != i
                    {
                        commands.index = i;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |ui, _, _, cx| ui.run_command(action.clone(), cx))),
        )
    }

    fn selected(&self) -> Option<Action> {
        Some(self.items[self.matches.get(self.index)?.0].action.clone())
    }
}

impl Workspace {
    pub(super) fn open_commands(&mut self, cx: &mut Context<Self>) {
        use Action::*;
        let mut commands = Commands::default();
        let mut push = |action, icon, title: &str, detail: String| {
            let category = match action {
                Plugin(_) => self.t("插件", "Plugins"),
                Project(_) => self.t("项目", "Projects"),
                Template(..) => self.t("命令模板", "Templates"),
                _ => self.t("操作", "Actions"),
            };
            commands.items.push(Item {
                action,
                category,
                icon,
                title: title.to_owned(),
                detail,
            });
        };
        push(
            New,
            TERMINAL,
            self.t("新建终端", "New terminal"),
            self.shortcut_label("t"),
        );
        push(
            History,
            HISTORY,
            self.t("打开历史会话", "Open session history"),
            self.shortcut_label("sessions"),
        );
        let target = self.active();
        if let Some(id) = target {
            if let Some(label) = self.chat_toggle_label(id) {
                push(Chat(id), BOT, label, String::new());
            }
            push(
                Split(id, false),
                SPLIT,
                self.t("向右分屏", "Split right"),
                self.t("新建空终端", "New shell").into(),
            );
            push(
                Split(id, true),
                SPLIT_DOWN,
                self.t("向下分屏", "Split down"),
                self.t("新建空终端", "New shell").into(),
            );
            if self.current().is_some_and(|layout| layout.split()) {
                push(
                    Merge(id),
                    GRID,
                    self.prefs.appearance.splits.unsplit_label(self.lang()),
                    self.shortcut_label("d"),
                );
            }
        }
        if self.prefs.light {
            push(
                Theme,
                MOON,
                self.t("切换到暗色主题", "Switch to dark theme"),
                String::new(),
            );
        } else {
            push(
                Theme,
                SUN,
                self.t("切换到亮色主题", "Switch to light theme"),
                String::new(),
            );
        }
        for project in &self.prefs.projects {
            push(
                Project(project.id),
                FOLDER,
                &project.name,
                project.path.display().to_string(),
            );
        }
        if let Some(id) = target {
            for (key, item) in self.command_templates(id) {
                push(
                    Template(id, key),
                    COMMAND,
                    &item.name,
                    self.t("仅填入，不执行", "Insert only").into(),
                );
            }
        }
        for shortcut in self.plugins.commands_at("palette", self.lang()) {
            push(
                Plugin(shortcut.clone()),
                shortcut.glyph,
                &shortcut.title,
                shortcut.plugin,
            );
        }
        commands.filter();
        self.commands = Some(commands);
        cx.notify();
    }

    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.prefs.appearance.general.follow = false;
        self.prefs.light = !self.prefs.light;
        self.save();
        cx.notify();
    }

    fn run_command(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.commands.take().is_none() {
            return;
        }
        self.preedit.clear();
        cx.notify();
        match action {
            Action::Plugin(shortcut) => self.invoke_plugin(shortcut, cx),
            Action::New => self.new_shell(cx),
            Action::History => self.open_sessions(None, cx),
            Action::Split(id, vertical) if self.active() == Some(id) => {
                if self.layout_locked(cx) {
                    return;
                }
                let before = self.tabs.len();
                self.new_shell(cx);
                if let Some(new) = self.tabs.get(before) {
                    self.pair_tabs(id, new.id, vertical, cx);
                }
            }
            Action::Merge(id) if self.active() == Some(id) => self.merge_pane(id, cx),
            Action::Chat(id) if self.active() == Some(id) => self.toggle_chat(id, cx),
            Action::Theme => self.toggle_theme(cx),
            Action::Project(id) if self.prefs.project(id).is_some() => {
                self.choose(id, cx);
                self.launch_project(cx);
            }
            Action::Template(id, key) => self.insert_command_template(id, key, cx),
            _ => self.show(self.t("目标已变更", "Target changed"), cx),
        }
    }

    pub(crate) fn command_insert(&mut self, text: &str) {
        if let Some(commands) = &mut self.commands {
            commands.line.insert(text, 256);
            commands.filter();
        }
    }

    pub(super) fn command_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let name = key.key.as_str();
        let toggle = self.prefs.appearance.shortcut_action(key, false) == Some("palette");
        if event.is_held && (toggle || matches!(name, "enter" | "escape")) {
            return;
        }
        let Some(commands) = &mut self.commands else {
            return;
        };
        if toggle || name == "escape" {
            self.commands = None;
        } else if key.modifiers.control {
            match name {
                "a" => commands.line.select_all(),
                "c" if commands.line.selected() => cx.write_to_clipboard(
                    ClipboardItem::new_string(commands.line.selected_text().to_owned()),
                ),
                "v" if !event.is_held => self.paste(cx),
                _ => {}
            }
        } else {
            match name {
                "enter" => {
                    if let Some(action) = commands.selected() {
                        self.run_command(action, cx);
                    }
                }
                "up" | "down" => {
                    commands.index = if name == "up" {
                        commands.index.saturating_sub(1)
                    } else {
                        (commands.index + 1).min(commands.matches.len().saturating_sub(1))
                    };
                    if let Some(&(_, row)) = commands.matches.get(commands.index) {
                        commands.scroll.scroll_to_item(
                            if commands.index == 0 { 0 } else { row },
                            ScrollStrategy::Nearest,
                        );
                    }
                }
                _ => {
                    commands.line.edit(name);
                    if matches!(name, "backspace" | "delete") {
                        commands.filter();
                    }
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn command_view(&self, commands: &Commands, p: Theme, cx: &Context<Self>) -> Div {
        let count = commands.rows.len();
        let list = col()
            .w_full()
            .min_h_0()
            .p(px(7.))
            .when(count == 0, |el| {
                el.child(text(self.t("无匹配结果", "No matches"), 13., p.muted).p(px(24.)))
            })
            .when(count > 0, |el| {
                el.child(
                    uniform_list(
                        "command-list",
                        count,
                        cx.processor(move |ui, range: std::ops::Range<usize>, _, cx| {
                            let Some(commands) = &ui.commands else {
                                return Vec::new();
                            };
                            range.map(|pos| commands.row_view(pos, p, cx)).collect()
                        }),
                    )
                    .w_full()
                    .h(px(34. * count.min(9) as f32))
                    .track_scroll(&commands.scroll),
                )
            });
        let card = col()
            .w(px(520.))
            .max_w_full()
            .min_h_0()
            .bg(rgb(p.panel))
            .shadow_lg()
            .rounded_xl()
            .border_1()
            .border_color(rgb(p.line))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                row()
                    .flex_none()
                    .p(px(12.))
                    .gap(px(9.))
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .child(icon(SEARCH, 16., p.sub))
                    .child(self.line_field(
                        &commands.line,
                        self.t("输入命令或搜索项目…", "Search commands or projects…"),
                        p,
                        cx,
                    )),
            )
            .child(list)
            .child(
                row()
                    .flex_none()
                    .px(px(15.))
                    .h(px(32.))
                    .justify_between()
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(text(
                        self.t(
                            "↑ ↓  导航      Enter  选择      Esc  关闭",
                            "↑ ↓  Navigate      Enter  Select      Esc  Close",
                        ),
                        11.,
                        p.sub,
                    ))
                    .child(text(self.shortcut_label("palette"), 11., p.muted)),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000055))
            .flex()
            .flex_col()
            .items_center()
            .pt(gpui::relative(0.12))
            .pb(px(10.))
            .px(px(12.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ui, _, _, cx| {
                    ui.commands = None;
                    ui.preedit.clear();
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(card)
    }
}

#[test]
fn fuzzy_command_search_matches_label_or_path_and_resets_selection() {
    let mut commands = Commands::default();
    for label in ["新建终端", "CLI-Manager"] {
        commands.items.push(Item {
            action: Action::New,
            category: "",
            icon: TERMINAL,
            title: label.into(),
            detail: "F:/gitRepository".into(),
        });
    }
    for (query, hits) in [("cMg", 1), ("新终", 1), ("GIT", 2), ("missing", 0)] {
        commands.index = 1;
        commands.line = Line::from_text(query.into());
        commands.filter();
        assert_eq!(commands.matches.len(), hits);
        assert_eq!(commands.index, 0);
        assert_eq!(commands.selected().is_some(), hits > 0);
    }
}
