use super::{Draft, Editor, Line, Tool, Workspace, provider::code::Slot};
use crate::{connections::ProjectProxy, style::*};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Context, Div, FontWeight, MouseButton, anchored,
    deferred, div, point, prelude::*, px, rgb, rgba, size,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Picker {
    Parent,
    Cli,
    Shell,
    Path,
    Args,
    Connection,
    Proxy,
}

#[derive(Clone, PartialEq)]
pub(super) enum Value {
    Parent(Option<u64>),
    Cli(Option<Tool>),
    Shell(Option<Tool>),
    Path(String),
    Args(String),
    Connection(Option<String>),
    Proxy(ProjectProxy),
}

pub(super) struct Choice {
    pub(super) value: Value,
    label: String,
}

fn choice(value: Value, label: impl Into<String>) -> Choice {
    Choice {
        value,
        label: label.into(),
    }
}

pub(crate) fn tool_icon(tool: Tool, p: Theme) -> Div {
    let base = row()
        .size(px(16.))
        .flex_none()
        .justify_center()
        .rounded(px(3.));
    let (shape, color) = match tool {
        Tool::Cmd => return base.bg(rgb(0x424244)).child(icon(TERMINAL, 13., 0xd4d4da)),
        Tool::PowerShell | Tool::Pwsh => {
            return base
                .bg(rgb(if tool == Tool::Pwsh {
                    0x6545a2
                } else {
                    0x316ed5
                }))
                .child(icon(TERMINAL, 14., 0xffffff));
        }
        Tool::Ssh => (TRANSFER, p.blue),
        Tool::CustomShell(_) => (TERMINAL, p.blue),
        Tool::GitBash => (
            "M12 2l10 10-10 10L2 12zM7 7l9 9M11 11v6M10 10h2v2h-2zM10 16h2v2h-2z",
            0xf05b38,
        ),
        Tool::Wsl => (
            "M8 9V6a4 4 0 0 1 8 0v3c5 7 5 10 0 11H8c-5-1-5-4 0-11M10 7h.2M14 7h.2M10 10l2 1 2-1M6 21h3M15 21h3",
            0xe8ac43,
        ),
        Tool::Claude => (STAR, 0xdb775a),
        Tool::Codex => return base.child(codex_mark(16., p.sub)),
        Tool::Pi => return base.child(text("π", 16., p.sub)),
        Tool::Agy => (
            "M2 21Q6 18 8 9Q12-4 16 9Q18 18 22 21Q18 21 14 14Q12 10 10 14Q6 21 2 21Z",
            p.blue,
        ),
        Tool::Grok => ("M19 5a9 9 0 1 1-5-2M2 22L22 2", p.text),
        Tool::OpenCode => ("M5 4H19V20H5ZM8 7H16V16H8Z", p.text),
        Tool::Gemini => ("M4 3h16v18H4ZM8 8l4 4-4 4M13 16h3", p.blue),
        Tool::Copilot => (
            "M4 11V7Q4 3 12 3T20 7V11M4 10H2V16H4Q12 23 20 16H22V10H20M4 16V10Q11 13 12 6Q13 13 20 10V16M9 14v2M15 14v2",
            0x9377f2,
        ),
        Tool::Cline => (
            "M12 2V6M6 6H18Q21 6 21 10V16Q21 20 17 20H7Q3 20 3 16V10Q3 6 6 6ZM8 11V15M16 11V15M1 11V15M23 11V15",
            p.text,
        ),
        Tool::DeepSeek | Tool::Kimi | Tool::Qwen | Tool::ZCode => {
            let family = if tool == Tool::ZCode {
                "zhipu"
            } else {
                tool.proxy_id()
            };
            return base.child(
                crate::pricing::icons::vendor_mark(family, p)
                    .unwrap_or_else(|| icon(TERMINAL, 16., p.sub))
                    .size(px(16.)),
            );
        }
    };
    base.child(icon(shape, 16., color))
}

impl Editor {
    pub(super) fn select(&mut self, value: &Value) {
        match value {
            Value::Parent(id) => self.parent = *id,
            Value::Cli(tool) => {
                if self.tool != *tool {
                    self.fields[2] = Line::default();
                    self.tool = *tool;
                    if self.index == 2 && tool.is_none() {
                        self.index = 0;
                    }
                }
            }
            Value::Args(args) => {
                self.fields[2] = Line::from_text(args.clone());
                self.index = 2;
            }
            Value::Connection(ssh) => self.ssh = ssh.clone(),
            Value::Proxy(proxy) => self.proxy = *proxy,
            Value::Path(path) => {
                self.fields[1] = Line::from_text(path.clone());
                self.index = 1;
            }
            Value::Shell(tool) => self.shell = *tool,
        }
        if self.index == 4 && !self.startup_visible() {
            self.index = 0;
        }
        self.picker = None;
        self.error = None;
    }

    fn selected(&self, value: &Value) -> bool {
        match value {
            Value::Parent(id) => self.parent == *id,
            Value::Cli(tool) => self.tool == *tool,
            Value::Shell(tool) => self.shell == *tool,
            Value::Path(path) => path.is_empty(),
            Value::Args(args) => self.fields[2].query == *args,
            Value::Connection(ssh) => self.ssh == *ssh,
            Value::Proxy(proxy) => self.proxy == *proxy,
        }
    }
}

impl Workspace {
    pub(super) fn editor_choices(&self, e: &Editor, kind: Picker) -> Vec<Choice> {
        match kind {
            Picker::Parent => {
                let mut options = vec![choice(Value::Parent(None), self.t("根目录", "Root"))];
                for f in &self.prefs.folders {
                    let mut names = Vec::new();
                    let mut folder = Some(f);
                    while let Some(node) = folder {
                        if matches!(e.draft,Draft::Folder(own) if own==node.id) {
                            names.clear();
                            break;
                        }
                        names.push(node.name.as_str());
                        folder = node.parent.and_then(|id| self.prefs.folder(id));
                    }
                    if !names.is_empty() {
                        names.reverse();
                        options.push(choice(Value::Parent(Some(f.id)), names.join(" / ")));
                    }
                }
                options[1..].sort_by(|a, b| a.label.cmp(&b.label));
                options
            }
            Picker::Connection => {
                let mut items = vec![choice(
                    Value::Connection(None),
                    self.t("本地 · CLI 或 Shell", "Local · CLI or shell"),
                )];
                items.extend(self.prefs.connections.hosts.iter().map(|host| {
                    let group = if host.group.is_empty() {
                        String::new()
                    } else {
                        format!("{} / ", host.group)
                    };
                    choice(
                        Value::Connection(Some(host.name.clone())),
                        format!("SSH   ·   {group}{}", host.name),
                    )
                }));
                items
            }
            Picker::Proxy => vec![
                choice(
                    Value::Proxy(ProjectProxy::Follow),
                    self.t("跟随 CLI 的代理配置", "Follow CLI proxy"),
                ),
                choice(Value::Proxy(ProjectProxy::Direct), self.t("直连", "Direct")),
                choice(
                    Value::Proxy(ProjectProxy::Global),
                    self.t("使用全局代理规则", "Global proxy rule"),
                ),
                choice(
                    Value::Proxy(ProjectProxy::System),
                    self.t("继承系统环境", "Inherit environment"),
                ),
            ],
            Picker::Args => {
                let mut items = vec![choice(
                    Value::Args(String::new()),
                    self.t("清空参数", "Clear arguments"),
                )];
                if let Some(tool) = e.tool {
                    items.extend(
                        self.prefs
                            .recent_args(tool)
                            .into_iter()
                            .map(|args| choice(Value::Args(args.to_owned()), args)),
                    );
                }
                items
            }
            Picker::Path => {
                let mut v = vec![choice(
                    Value::Path(String::new()),
                    self.t("自定义路径", "Custom path"),
                )];
                if let Some(home) = dirs::home_dir() {
                    v.push(choice(
                        Value::Path(home.display().to_string()),
                        self.t("主目录", "Home"),
                    ));
                }
                if let Some(path) = self.project_dir() {
                    v.push(choice(
                        Value::Path(path.display().to_string()),
                        self.t("当前项目", "Current project"),
                    ));
                }
                v
            }
            Picker::Cli => std::iter::once(choice(
                Value::Cli(None),
                self.t("不使用 CLI · 仅 Shell", "Shell only"),
            ))
            .chain(
                Tool::CLIS
                    .into_iter()
                    .map(|t| choice(Value::Cli(Some(t)), t.command())),
            )
            .collect(),
            Picker::Shell => self
                .prefs
                .enabled_shells()
                .map(|t| choice(Value::Shell(Some(t)), self.prefs.tool_label(t)))
                .chain(std::iter::once(choice(
                    Value::Shell(None),
                    format!(
                        "{} · {}",
                        self.t("跟随默认", "Default"),
                        self.prefs.tool_label(self.prefs.shell)
                    ),
                )))
                .collect(),
        }
    }

    pub(super) fn toggle_picker(&mut self, kind: Picker, cx: &mut Context<Self>) {
        let Some(e) = &self.editor else { return };
        if e.pending.is_some() {
            return;
        }
        let selected = self
            .editor_choices(e, kind)
            .iter()
            .position(|it| e.selected(&it.value))
            .unwrap_or(0);
        if let Some(e) = &mut self.editor {
            self.preedit.clear();
            e.picker = (e.picker != Some(kind)).then_some(kind);
            e.highlight = selected;
            e.menu_scroll = Default::default();
            e.menu_scroll.scroll_to_item(selected);
            if kind == Picker::Shell {
                e.form_scroll
                    .scroll_to_item(if e.tool.is_some() { 5 } else { 4 });
            }
        }
        cx.notify();
    }

    fn editor_pick(&self, e: &Editor, kind: Picker, p: Theme, cx: &Context<Self>) -> Div {
        let options = self.editor_choices(e, kind);
        let open = e.picker == Some(kind);
        let width = match kind {
            Picker::Args => 92.,
            Picker::Path => 128.,
            _ => 502.,
        };
        let menu_width = if kind == Picker::Args { 390. } else { width };
        let option_label = |it: &Choice, active: bool| {
            let mut label = row().flex_1().min_w_0().gap(px(10.));
            match it.value {
                Value::Cli(Some(t)) | Value::Shell(Some(t)) => label = label.child(tool_icon(t, p)),
                Value::Shell(None) => label = label.child(tool_icon(self.prefs.shell, p)),
                Value::Parent(_) => label = label.child(icon(FOLDER, 15., p.blue)),
                Value::Cli(None) => label = label.child(icon(TERMINAL, 15., p.muted)),
                Value::Path(_) => {}
                Value::Args(_) => label = label.child(icon(HISTORY, 14., p.muted)),
                Value::Connection(_) => label = label.child(icon(TERMINAL, 14., p.blue)),
                Value::Proxy(_) => label = label.child(icon(TRANSFER, 14., p.blue)),
            }
            label
                .child(text(&it.label, 13.5, if active { p.accent } else { p.text }).truncate())
                .when_some(
                    if let Value::Cli(Some(t)) = it.value {
                        Some(t)
                    } else {
                        None
                    },
                    |el, t| el.child(text(t.agent_label(), 12., p.muted).truncate()),
                )
        };
        let selected = options.iter().find(|v| e.selected(&v.value));
        let trigger = row()
            .id(("pick", kind as usize))
            .w_full()
            .h(px(36.))
            .px(px(11.))
            .gap(px(8.))
            .rounded_lg()
            .bg(rgb(p.rail))
            .border_1()
            .border_color(rgb(if open { p.accent } else { p.line }))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(p.hover)))
            .when_some(selected.filter(|_| kind != Picker::Args), |el, it| {
                el.child(option_label(it, false))
            })
            .when(kind == Picker::Args, |el| {
                el.child(text(self.t("最近", "Recent"), 13., p.sub).flex_1())
            })
            .child(icon(DOWN, 13., p.muted))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if open {
                    if let Some(e) = &mut ui.editor {
                        e.picker = None;
                    }
                    cx.notify();
                } else {
                    ui.toggle_picker(kind, cx);
                }
            }));
        col()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(36.))
            .child(trigger)
            .when(open, |el| {
                let menu = col()
                    .id(("options", kind as usize))
                    .occlude()
                    .w(px(menu_width))
                    .max_h(px(266.))
                    .overflow_y_scroll()
                    .track_scroll(&e.menu_scroll)
                    .shadow_lg()
                    .rounded_lg()
                    .p(px(4.))
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                        if let Some(e) = &mut ui.editor
                            && e.picker == Some(kind)
                        {
                            e.picker = None;
                            cx.notify();
                        }
                    }))
                    .children(options.iter().enumerate().map(|(index, it)| {
                        let checked = e.selected(&it.value);
                        let value = it.value.clone();
                        row()
                            .id(("option", index))
                            .w_full()
                            .flex_none()
                            .h(px(32.))
                            .rounded_md()
                            .px(px(10.))
                            .cursor_pointer()
                            .when(index == e.highlight, |r| r.bg(rgb(p.hover)))
                            .hover(move |r| r.bg(rgb(p.active)))
                            .child(option_label(it, checked))
                            .when(checked, |r| r.child(icon(CHECK, 14., p.accent)))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(e) = &mut ui.editor
                                    && e.pending.is_none()
                                {
                                    e.select(&value);
                                }
                                cx.notify();
                            }))
                    }));
                el.child(
                    div().absolute().left_0().top_0().child(
                        deferred(
                            anchored()
                                .position_mode(AnchoredPositionMode::Local)
                                .attach(
                                    Bounds::new(Default::default(), size(px(width), px(36.))),
                                    Anchor::BottomLeft,
                                )
                                .offset(point(px(width - menu_width), px(4.)))
                                .child(menu),
                        )
                        .with_priority(3),
                    ),
                )
            })
    }
    fn editor_colors(&self, e: &Editor, p: Theme, cx: &Context<Self>) -> Div {
        row().gap(px(7.)).children(
            std::iter::once(None)
                .chain(NODE_COLORS.into_iter().map(Some))
                .enumerate()
                .map(|(i, color)| {
                    let checked = e.color == color;
                    row()
                        .id(("editor-color", i))
                        .h(px(27.))
                        .px(px(4.))
                        .rounded_full()
                        .cursor_pointer()
                        .border_1()
                        .border_color(rgb(if checked { p.accent } else { p.bg }))
                        .hover(move |r| r.bg(rgb(p.hover)))
                        .when_some(color, |r, c| {
                            r.child(
                                row()
                                    .size(px(17.))
                                    .justify_center()
                                    .rounded_full()
                                    .bg(rgb(c))
                                    .when(checked, |d| d.child(icon(CHECK, 13., 0xffffff))),
                            )
                        })
                        .when(color.is_none(), |r| {
                            r.px(px(10.)).child(text(
                                self.t("默认", "Default"),
                                12.,
                                if checked { p.accent } else { p.muted },
                            ))
                        })
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(e) = &mut ui.editor
                                && e.pending.is_none()
                            {
                                e.color = color;
                                e.picker = None;
                            }
                            cx.notify();
                        }))
                }),
        )
    }

    pub fn editor_view(&self, e: &Editor, p: Theme, cx: &Context<Self>) -> Div {
        let title = match e.draft {
            Draft::New => self.t("新增终端", "Add terminal"),
            Draft::Project {
                duplicate: true, ..
            } => self.t("克隆终端配置", "Clone terminal"),
            Draft::Project { .. } => self.t("编辑终端", "Edit terminal"),
            Draft::Folder(_) => self.t("修改目录", "Edit folder"),
            Draft::Reference { id: None, .. } => {
                self.t("引用已有配置", "Reference an existing configuration")
            }
            Draft::Reference { .. } => self.t("编辑配置引用", "Edit configuration reference"),
            Draft::Managed(ref form) => return self.managed_view(e, form, p, cx),
        };
        let section = |label: &'static str, required: bool| {
            col().flex_none().gap(px(5.)).child(
                row()
                    .gap(px(3.))
                    .child(text(label, 12.5, p.sub).font_weight(FontWeight::SEMIBOLD))
                    .when(required, |r| r.child(text("*", 12., p.accent))),
            )
        };
        let field = |index: usize, hint: &'static str| {
            let focus = e.index == index && e.pending.is_none();
            let value = &e.fields[index];
            let h = 36.;
            row()
                .id(("field", index))
                .h(px(h))
                .flex_1()
                .min_w_0()
                .cursor_text()
                .when(focus, |r| {
                    r.child(
                        self.line_field(value, hint, p, cx)
                            .h(px(h))
                            .bg(rgb(p.rail))
                            .rounded_lg(),
                    )
                })
                .when(!focus, |r| {
                    r.child(
                        row()
                            .px(px(10.))
                            .w_full()
                            .h_full()
                            .rounded_lg()
                            .bg(rgb(p.rail))
                            .border_1()
                            .border_color(rgb(p.line))
                            .child(
                                text(
                                    if value.query.is_empty() {
                                        hint
                                    } else {
                                        &value.query
                                    },
                                    13.5,
                                    if value.query.is_empty() {
                                        p.muted
                                    } else {
                                        p.text
                                    },
                                )
                                .truncate(),
                            ),
                    )
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ui, _, window, cx| {
                        if let Some(e) = &mut ui.editor
                            && e.pending.is_none()
                        {
                            e.index = index;
                            e.picker = None;
                            ui.preedit.clear();
                            window.focus(&ui.focus, cx);
                            cx.notify();
                        }
                    }),
                )
        };
        let browse = || {
            p.icon_button("editor-browse", FOLDER)
                .size(px(34.))
                .bg(rgb(p.rail))
                .tooltip(p.tip(self.t("浏览…", "Browse…")))
                .on_click(cx.listener(|ui, _, _, cx| ui.browse_editor(cx)))
        };
        let mut form = col()
            .id("edit-content")
            .track_scroll(&e.form_scroll)
            .min_h_0()
            .overflow_y_scroll()
            .px(px(19.))
            .py(px(14.))
            .gap(px(12.))
            .child(
                section(self.t("名称", "Name"), !e.terminal()).child(row().child(field(
                    0,
                    if e.terminal() {
                        self.t("默认使用工作目录名", "Defaults to the folder name")
                    } else {
                        self.t("输入名称", "Name")
                    },
                ))),
            );
        if let Draft::Reference { tool, .. } = e.draft {
            let claude = tool == Tool::Claude;
            let title = if claude {
                self.t("Claude 设置", "Claude settings")
            } else {
                "Codex profile"
            };
            let hint = if claude {
                r"C:\profiles\team.json"
            } else {
                self.t("本机已有的 profile 名称", "Existing local profile name")
            };
            let notice=self.t(
                "只引用已有配置，不要填写密钥。修改会影响所有关联项目的新会话。",
                "References only. Do not enter keys. Changes affect new sessions in linked projects.",
            );
            form = form
                .child(
                    section(title, true).child(
                        row()
                            .gap(px(6.))
                            .child(field(1, hint))
                            .when(claude, |el| el.child(browse())),
                    ),
                )
                .child(text(notice, 12., p.muted));
        } else {
            if e.terminal() {
                form = form.child(
                    section(self.t("路径", "Path"), true).child(
                        row()
                            .w_full()
                            .gap(px(7.))
                            .child(self.editor_pick(e, Picker::Path, p, cx))
                            .child(field(1, self.t("输入本地绝对路径", "Absolute local path")))
                            .child(browse()),
                    ),
                );
            }
            form = form.child(
                section(self.t("分组", "Group"), false).child(self.editor_pick(
                    e,
                    Picker::Parent,
                    p,
                    cx,
                )),
            );
            if e.terminal() {
                form = form
                    .child(
                        section(self.t("CLI 工具", "CLI tool"), false).child(self.editor_pick(
                            e,
                            Picker::Cli,
                            p,
                            cx,
                        )),
                    )
                    .when(e.tool.is_some(), |r| {
                        r.child(
                            section(self.t("CLI 启动参数", "CLI arguments"), false).child(
                                row().gap(px(6.)).child(field(
                                    2,
                                    self.t(
                                        "可选 · 空格分隔，带空格的参数用引号",
                                        "Optional · quote arguments containing spaces",
                                    ),
                                )).child(self.editor_pick(e,Picker::Args,p,cx)),
                            ),
                        )
                    })
                    .child(section("Shell", false).child(self.editor_pick(e, Picker::Shell, p, cx)))
                    .when(e.startup_visible(), |el| {
                        el.child(section(self.t("启动命令", "Startup command"), false)
                            .child(self.code_box(Slot::Startup, &e.startup, e.index == 4, 78., p, cx))
                            .child(text(self.t(
                                "仅启动此项目时执行，多行会合并为一条命令。留空只打开 Shell。",
                                "Runs at project launch. Lines are joined. Leave empty for a plain shell.",
                            ), 11.5, p.muted)))
                    })
                    .child(
                        section(self.t("环境变量（JSON）", "Environment (JSON)"), false)
                            .child(self.code_box(Slot::Environment, &e.environment, e.index == 3, 78., p, cx))
                            .child(text(
                                self.t(
                                    "配置以明文保存在本机，请勿填写密钥或密码。",
                                    "Stored locally in plain text. Do not enter secrets.",
                                ),
                                11.5,
                                p.muted,
                            )),
                    )
                    .child(section(self.t("默认连接","Default connection"),false)
                        .child(self.editor_pick(e,Picker::Connection,p,cx))
                        .child(text(if e.ssh.is_some(){
                            self.t("SSH 只连接所选主机；文件、Git、CLI 与 Shell 仍在本地。","SSH only connects the selected host. Files, Git, CLI and shell stay local.")
                        }else{self.t("可在设置 → SSH 主机中添加可选连接。","Add connections in Settings → SSH hosts.")},11.5,p.muted)))
                    .child(section(self.t("本地 CLI 代理","Local CLI proxy"),false)
                        .child(self.editor_pick(e,Picker::Proxy,p,cx)));
            }
            form = form.child(
                section(self.t("外观标记", "Color tag"), false).child(self.editor_colors(e, p, cx)),
            );
        }
        let submit = if e.pending.is_some() {
            self.t("请稍候…", "Working…")
        } else if matches!(e.draft, Draft::New) {
            if e.ssh.is_some() {
                self.t("创建并连接 SSH", "Create and connect SSH")
            } else {
                self.t("创建并启动", "Create and run")
            }
        } else {
            self.t("保存", "Save")
        };
        let header = col()
            .px(px(19.))
            .py(px(13.))
            .gap(px(4.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                row()
                    .child(
                        text(title, 17., p.text)
                            .flex_1()
                            .font_weight(FontWeight::BOLD),
                    )
                    .child(p.icon_button("close-edit", CROSS).on_click(cx.listener(
                        |ui, _, _, cx| {
                            ui.reset_input();
                            cx.notify();
                        },
                    ))),
            )
            .when(e.terminal(), |r| {
                r.child(text(
                    self.t(
                        "配置本地项目。CLI 独立启动，Shell 用于普通终端。",
                        "Local project. The CLI launches directly; Shell is for terminal sessions.",
                    ),
                    12.,
                    p.muted,
                ))
            });
        let footer = col()
            .flex_none()
            .px(px(19.))
            .py(px(12.))
            .gap(px(7.))
            .border_t_1()
            .border_color(rgb(p.line))
            .when_some(e.error.as_ref(), |r, err| r.child(text(err, 12., p.red)))
            .child(
                row()
                    .gap(px(9.))
                    .when(e.terminal(), |r| {
                        r.child(text(
                            self.t("F4  选择 Shell", "F4  Choose Shell"),
                            12.,
                            p.muted,
                        ))
                    })
                    .child(div().flex_1())
                    .child(
                        p.button("cancel-edit", self.t("取消", "Cancel"))
                            .min_w(px(80.))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.reset_input();
                                cx.notify();
                            })),
                    )
                    .child(
                        p.primary("save-edit")
                            .min_w(px(80.))
                            .h(px(33.))
                            .child(submit)
                            .when(e.pending.is_some(), |r| r.opacity(0.5))
                            .on_click(cx.listener(|ui, _, _, cx| ui.submit_editor(cx))),
                    ),
            );
        col()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000095))
            .items_center()
            .justify_center()
            .py(px(14.))
            .child(
                col()
                    .w(px(542.))
                    .max_h_full()
                    .min_h_0()
                    .rounded_xl()
                    .bg(rgb(p.bg))
                    .border_1()
                    .border_color(rgb(p.line))
                    .shadow_lg()
                    .child(header)
                    .child(form)
                    .child(scroll_hint(&e.form_scroll, p))
                    .child(footer),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn startup_is_multiline_and_exclusive_with_cli_or_ssh() {
        let mut editor = Editor::new(Draft::New, String::new(), None, None);
        editor.focus(4);
        editor.insert("conda activate qa && ^\r\n python main.py");
        assert_eq!(
            editor.startup_cmd(),
            "conda activate qa && ^\n python main.py"
        );
        editor.select(&Value::Cli(Some(Tool::Codex)));
        assert!(editor.startup_cmd().is_empty());
        assert_ne!(editor.index, 4);
        editor.fields[2] = Line::from_text("--version".into());
        assert_eq!(editor.cli_args(), "--version");
        editor.select(&Value::Cli(None));
        assert!(editor.cli_args().is_empty());
        assert!(!editor.startup_cmd().is_empty());
        editor.select(&Value::Connection(Some("remote".into())));
        assert!(editor.startup_cmd().is_empty());
    }
    #[test]
    fn cli_changes_do_not_reuse_arguments_or_change_shell() {
        let mut editor = Editor::new(Draft::New, String::new(), Some(2), None);
        editor.select(&Value::Shell(Some(Tool::Cmd)));
        editor.select(&Value::Cli(Some(Tool::Codex)));
        editor.fields[2] = Line::from_text("demo".to_owned());
        editor.select(&Value::Cli(Some(Tool::Agy)));
        assert_eq!(editor.shell, Some(Tool::Cmd));
        assert!(editor.fields[2].query.is_empty());
        assert_eq!(editor.parent, Some(2));
    }
}
impl crate::model::Settings {
    // Only suggest arguments that still exist in a saved project. Never retain a second copy.
    fn recent_args(&self, tool: Tool) -> Vec<&str> {
        let mut values = Vec::new();
        let launches = self
            .history
            .iter()
            .filter(|h| h.tool == tool)
            .filter_map(|h| self.project(h.project));
        for project in launches.chain(self.projects.iter().rev()) {
            let args = project.args.trim();
            if project.tool == Some(tool) && !args.is_empty() && !values.contains(&args) {
                values.push(args);
                if values.len() == 12 {
                    break;
                }
            }
        }
        values
    }
}

#[test]
fn suggestions_keep_tools_separate_and_forget_removed_arguments() {
    let mut prefs = crate::model::Settings::default();
    let id = prefs.select("sample".into());
    let item = prefs.project_mut(id).unwrap();
    item.tool = Some(Tool::Codex);
    item.args = "--help".into();
    prefs.record(id, Tool::Codex);
    assert_eq!(prefs.recent_args(Tool::Codex), vec!["--help"]);
    assert!(prefs.recent_args(Tool::Claude).is_empty());
    prefs.project_mut(id).unwrap().args.clear();
    assert!(prefs.recent_args(Tool::Codex).is_empty());
}
