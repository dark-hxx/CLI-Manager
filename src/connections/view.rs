use super::{Connections, HOST_LIMIT, Host, Language, Proxy, Tool};
use crate::{
    find::Line,
    settings::Section,
    style::{ADD, CHECK, FOLDER, PEN, TRASH, Theme, col, icon, row, symbols, text},
    workspace::{Page, Workspace},
};
use gpui::{ClipboardItem, Div, FontWeight, Keystroke, prelude::*, px, rgb};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Inherit,
    Direct,
    Custom,
}

impl Mode {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Inherit => lang.t("继承", "Inherit"),
            Self::Direct => lang.t("直连", "Direct"),
            Self::Custom => lang.t("自定义", "Custom"),
        }
    }
}

impl Proxy {
    fn mode(&self) -> Mode {
        match self {
            Self::Inherit => Mode::Inherit,
            Self::Direct => Mode::Direct,
            Self::Custom { .. } => Mode::Custom,
        }
    }
}

#[derive(Default)]
enum Screen {
    #[default]
    List,
    EditHost(Option<Host>),
    Delete(Host),
    Import(Vec<Host>),
    Proxy(Option<Tool>, Mode),
}

#[derive(Default)]
pub(crate) struct ConnectionEditor {
    screen: Screen,
    fields: [Line; 5],
    focus: Option<usize>,
    error: Option<&'static str>,
}

impl ConnectionEditor {
    fn edit_host(original: Option<Host>) -> Self {
        let mut fields = ["", "", "", "", "22"].map(|s| Line::from_text(s.into()));
        if let Some(host) = &original {
            fields = [
                host.name.clone(),
                host.group.clone(),
                host.host.clone(),
                host.username.clone(),
                host.port.to_string(),
            ]
            .map(Line::from_text);
        }
        Self {
            screen: Screen::EditHost(original),
            fields,
            focus: Some(0),
            error: None,
        }
    }

    fn edit_proxy(tool: Option<Tool>, rule: &Proxy) -> Self {
        let mut editor = Self {
            screen: Screen::Proxy(tool, rule.mode()),
            ..Default::default()
        };
        if let Proxy::Custom { url, bypass } = rule {
            editor.fields[0] = Line::from_text(url.clone());
            editor.fields[1] = Line::from_text(bypass.clone());
            editor.focus = Some(0);
        }
        editor
    }

    fn focus(&mut self, index: usize) {
        self.focus = Some(index);
        let field = &mut self.fields[index];
        field.all = !field.query.is_empty();
    }

    fn save(&self, data: &mut Connections, lang: Language) -> Result<&'static str, &'static str> {
        let stale = lang.t(
            "主机已变化，请重新选择",
            "The host changed. Select it again.",
        );
        let value = |i: usize| self.fields[i].query.trim();
        match &self.screen {
            Screen::List => Err(stale),
            Screen::Import(items) => {
                let mut updated = data.clone();
                updated.hosts.extend_from_slice(items);
                if !updated.valid() {
                    return Err(stale);
                }
                *data = updated;
                Ok(lang.t(
                    "已导入 SSH 主机，未发起连接",
                    "SSH hosts imported. No connections opened.",
                ))
            }
            Screen::Delete(host) => {
                let index = data.hosts.iter().position(|h| h == host).ok_or(stale)?;
                data.hosts.remove(index);
                Ok(lang.t("已删除主机记录", "Host removed"))
            }
            Screen::EditHost(original) => {
                let host = Host {
                    name: value(0).into(),
                    group: value(1).into(),
                    host: value(2).into(),
                    username: value(3).into(),
                    port: if value(4).bytes().all(|c| c.is_ascii_digit()) {
                        value(4).parse().unwrap_or(0)
                    } else {
                        0
                    },
                };
                host.check(lang)?;
                if data.hosts.iter().any(|h| {
                    Some(h) != original.as_ref()
                        && h.name.to_lowercase() == host.name.to_lowercase()
                }) {
                    return Err(lang.t("主机名称已存在", "Host name already exists."));
                }
                if let Some(old) = original {
                    *data.hosts.iter_mut().find(|h| *h == old).ok_or(stale)? = host;
                } else if data.hosts.len() >= HOST_LIMIT {
                    return Err(lang.t("最多保存 128 台主机", "Up to 128 hosts are supported."));
                } else {
                    data.hosts.push(host);
                }
                Ok(lang.t("已保存 SSH 主机", "SSH host saved"))
            }
            Screen::Proxy(tool, mode) => {
                let rule = match mode {
                    Mode::Inherit => Proxy::Inherit,
                    Mode::Direct => Proxy::Direct,
                    Mode::Custom => Proxy::Custom {
                        url: value(0).into(),
                        bypass: value(1)
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(","),
                    },
                };
                if !rule.valid() {
                    return Err(lang.t(
                        "请检查代理地址和排除列表；不接受凭据、路径、查询或片段",
                        "Check the endpoint and bypass list. No credentials, path, query or fragment."
                    ));
                }
                if let Some(tool) = tool {
                    if *mode == Mode::Inherit {
                        data.cli.remove(tool.command());
                    } else {
                        data.cli.insert(tool.command().into(), rule);
                    }
                } else {
                    data.global = rule;
                }
                Ok(lang.t(
                    "代理已保存，仅影响新建 CLI 会话",
                    "Proxy saved for new CLI sessions.",
                ))
            }
        }
    }
}

impl Workspace {
    fn on_connections_page(&self) -> bool {
        self.page == Page::Settings && matches!(self.section, Section::Ssh | Section::Proxy)
    }

    pub(crate) fn connection_insert(&mut self, input: &str) -> bool {
        if !self.on_connections_page() {
            return false;
        }
        let Some(index) = self.connection_editor.focus else {
            return false;
        };
        let max = if self.section == Section::Proxy {
            1024
        } else {
            [64, 64, 253, 64, 5][index]
        };
        let line = &mut self.connection_editor.fields[index];
        let used = if line.all {
            0
        } else {
            line.query.chars().count()
        };
        if input.len() > max * 4
            || used + input.chars().count() > max
            || input.chars().any(char::is_control)
        {
            self.connection_editor.error = Some(self.t(
                "仅限单行，请检查长度",
                "Enter one line within the length limit.",
            ));
            return true;
        }
        line.insert(input, max);
        self.connection_editor.error = None;
        true
    }

    fn save_connection(&mut self, cx: &mut Context<Self>) {
        if !self.preedit.is_empty() || !self.provider_writable(cx) {
            return;
        }
        let renamed = match &self.connection_editor.screen {
            Screen::Delete(host)
                if self
                    .prefs
                    .projects
                    .iter()
                    .any(|item| item.ssh.as_deref() == Some(host.name.as_str())) =>
            {
                self.connection_editor.error = Some(self.t(
                    "有项目使用此主机，请先修改项目的默认连接",
                    "This host is assigned to a project. Change its default connection first.",
                ));
                cx.notify();
                return;
            }
            Screen::EditHost(Some(old)) => Some((
                old.name.clone(),
                self.connection_editor.fields[0].query.trim().to_owned(),
            )),
            _ => None,
        };
        match self
            .connection_editor
            .save(&mut self.prefs.connections, self.prefs.lang)
        {
            Ok(message) => {
                if let Some((old, new)) = renamed {
                    for project in &mut self.prefs.projects {
                        if project.ssh.as_deref() == Some(old.as_str()) {
                            project.ssh = Some(new.clone());
                        }
                    }
                }
                self.connection_editor = Default::default();
                self.save_provider_change(message.into(), cx);
            }
            Err(issue) => self.connection_editor.error = Some(issue),
        }
        cx.notify();
    }

    fn paste_hosts(&mut self, cx: &mut Context<Self>) {
        let input = zeroize::Zeroizing::new(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .unwrap_or_default(),
        );
        match self.prefs.connections.preview_hosts(&input, self.lang()) {
            Ok(items) => self.connection_editor.screen = Screen::Import(items),
            Err(issue) => self.show(issue, cx),
        }
        cx.notify();
    }

    pub(crate) fn connection_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.on_connections_page() {
            return false;
        }
        let ctrl = key.modifiers.control;
        let name = key.key.as_str();
        let editor = &mut self.connection_editor;
        let list = matches!(editor.screen, Screen::List);
        let editing = matches!(editor.screen, Screen::EditHost(_) | Screen::Proxy(..));
        match name {
            "escape" if !list => *editor = Default::default(),
            "n" if ctrl && list && self.section == Section::Ssh => {
                *editor = ConnectionEditor::edit_host(None)
            }
            "enter" if editing => self.save_connection(cx),
            "s" if ctrl && editing => self.save_connection(cx),
            "tab" if !list => {
                let Some(index) = editor.focus else {
                    return true;
                };
                let count = if self.section == Section::Ssh { 5 } else { 2 };
                editor.focus((index + if key.modifiers.shift { count - 1 } else { 1 }) % count);
            }
            _ => {
                let Some(index) = editor.focus else {
                    return false;
                };
                let field = &mut editor.fields[index];
                match name {
                    "a" if ctrl => field.all = !field.query.is_empty(),
                    "v" if ctrl => self.paste(cx),
                    "c" if ctrl && field.all => {
                        cx.write_to_clipboard(ClipboardItem::new_string(field.query.clone()))
                    }
                    "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                        field.edit(name);
                        editor.error = None;
                    }
                    _ => return ctrl,
                }
            }
        }
        cx.notify();
        true
    }

    fn connection_field(
        &self,
        idx: usize,
        title: &'static str,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let line = &self.connection_editor.fields[idx];
        let field = if self.connection_editor.focus == Some(idx) {
            self.line_field(line, hint, p, cx)
        } else {
            let empty = line.query.is_empty();
            row()
                .flex_1()
                .min_w_0()
                .h(px(30.))
                .px(px(9.))
                .rounded_md()
                .bg(rgb(p.bg))
                .border_1()
                .border_color(rgb(p.line))
                .child(
                    text(
                        if empty { hint } else { line.query.as_str() },
                        13.,
                        if empty { p.muted } else { p.text },
                    )
                    .truncate(),
                )
        };
        row()
            .gap(px(10.))
            .flex_none()
            .child(text(title, 13., p.sub).w(px(105.)).flex_none())
            .child(
                field
                    .id(("connection-field", idx))
                    .cursor_text()
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if ui.connection_editor.focus != Some(idx) {
                            ui.preedit.clear();
                            ui.connection_editor.focus(idx);
                            cx.notify();
                        }
                    })),
            )
    }

    fn connection_form(&self, p: Theme, cx: &Context<Self>) -> Div {
        let editor = &self.connection_editor;
        let mut panel = card(p);
        let mut submit = self.t("保存", "Save");
        match &editor.screen {
            Screen::List => return panel,
            Screen::Import(items) => {
                submit = self.t("确认导入", "Confirm import");
                panel = panel
                    .child(
                        text(
                            format!(
                                "{} · {}",
                                self.t("导入预览（不连接）", "Preview only · no connection"),
                                items.len()
                            ),
                            14.,
                            p.text,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .children(items.iter().map(|host| {
                        let label = host_label(host);
                        row()
                            .gap(px(10.))
                            .flex_none()
                            .child(text(&host.name, 13., p.text).flex_1().min_w_0().truncate())
                            .child(
                                text(&label, 13., p.sub)
                                    .min_w_0()
                                    .truncate()
                                    .id(format!("review-{}", host.name))
                                    .tooltip(p.tip(label)),
                            )
                    }));
            }
            Screen::Delete(host) => {
                submit = self.t("确认删除", "Delete");
                panel = panel
                    .child(text(
                        format!(
                            "{} · {}",
                            self.t("删除主机记录？", "Delete this host?"),
                            host.name
                        ),
                        14.,
                        p.red,
                    ))
                    .child(text(
                        self.t(
                            "不会关闭已打开的会话。",
                            "Open sessions will not be closed.",
                        ),
                        13.,
                        p.sub,
                    ));
            }
            Screen::EditHost(original) => {
                let title = if original.is_some() {
                    self.t("编辑主机", "Edit host")
                } else {
                    self.t("新增主机", "Add host")
                };
                panel = panel.child(text(title, 15., p.text).font_weight(FontWeight::SEMIBOLD));
                for (index, (title, hint)) in [
                    (self.t("名称", "Name"), self.t("主机显示名", "Display name")),
                    (self.t("分组", "Group"), self.t("可选", "Optional")),
                    (self.t("主机地址", "Address"), "example.invalid"),
                    (
                        self.t("用户名", "Username"),
                        self.t("留空使用 OpenSSH 默认值", "Leave empty for OpenSSH default"),
                    ),
                    (self.t("端口", "Port"), "22"),
                ]
                .into_iter()
                .enumerate()
                {
                    panel = panel.child(self.connection_field(index, title, hint, p, cx));
                }
            }
            Screen::Proxy(tool, mode) => {
                let title = tool.map_or(self.t("全局代理", "Global proxy"), Tool::label);
                panel = panel
                    .child(text(title, 15., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(row().gap(px(6.)).children(
                        [Mode::Inherit, Mode::Direct, Mode::Custom].map(|choice| {
                            let selected = choice == *mode;
                            p.button(("proxy-mode", choice as usize), choice.label(self.lang()))
                                .when(selected, |el| {
                                    el.bg(rgb(p.active))
                                        .border_color(rgb(p.accent))
                                        .child(icon(CHECK, 14., p.accent))
                                })
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.preedit.clear();
                                    let editor = &mut ui.connection_editor;
                                    if let Screen::Proxy(_, current) = &mut editor.screen {
                                        *current = choice;
                                        editor.focus = (choice == Mode::Custom).then_some(0);
                                        editor.error = None;
                                        cx.notify();
                                    }
                                }))
                        }),
                    ));
                if *mode == Mode::Custom {
                    panel = panel.child(self.connection_field(0,self.t("代理地址","Endpoint"),"http://127.0.0.1:8080",p,cx))
                        .child(self.connection_field(1,self.t("绕过代理","Bypass"),"localhost,127.0.0.1,.example.invalid",p,cx))
                        .child(text(self.t("允许 HTTP、HTTPS、SOCKS5；不保存凭据。绕过列表以逗号分隔。",
                            "HTTP, HTTPS or SOCKS5, without credentials. Separate bypass entries with commas."),12.,p.sub));
                }
            }
        }
        panel
            .when_some(editor.error, |el, error| el.child(text(error, 13., p.red)))
            .child(
                row()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        p.button("connection-cancel", self.t("取消", "Cancel"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.connection_editor = Default::default();
                                ui.preedit.clear();
                                cx.notify();
                            })),
                    )
                    .child(
                        p.primary("connection-save")
                            .h(px(32.))
                            .text_size(px(13.))
                            .child(submit)
                            .on_click(cx.listener(|ui, _, _, cx| ui.save_connection(cx))),
                    ),
            )
    }

    fn host_list(&self, p: Theme, cx: &Context<Self>) -> Div {
        let mut hosts: Vec<_> = self.prefs.connections.hosts.iter().collect();
        hosts.sort_by_key(|h| (&h.group, &h.name));
        let mut body = col().gap(px(8.)).child(
            row()
                .gap(px(8.))
                .justify_end()
                .child(
                    p.button("ssh-paste", self.t("粘贴配置…", "Paste config…"))
                        .tooltip(p.tip("OpenSSH · Host, HostName, User, Port"))
                        .on_click(cx.listener(|ui, _, _, cx| ui.paste_hosts(cx))),
                )
                .child(
                    p.primary("ssh-new")
                        .h(px(32.))
                        .text_size(px(13.))
                        .child(icon(ADD, 14., p.on_primary))
                        .child(self.t("新增主机", "Add host"))
                        .tooltip(p.tip("Ctrl+N"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.connection_editor = ConnectionEditor::edit_host(None);
                            cx.notify();
                        })),
                ),
        );
        if hosts.is_empty() {
            return body.child(card(p).child(text(
                self.t("尚未添加 SSH 主机。", "No SSH hosts yet."),
                13.,
                p.sub,
            )));
        }
        let mut group = None;
        for host in hosts {
            if group != Some(&host.group) {
                group = Some(&host.group);
                let label = if host.group.is_empty() {
                    self.t("未分组", "Ungrouped")
                } else {
                    host.group.as_str()
                };
                body = body.child(
                    row()
                        .gap(px(6.))
                        .mt(px(8.))
                        .child(icon(FOLDER, 14., p.muted))
                        .child(text(label, 12., p.sub)),
                );
            }
            let name = host.name.clone();
            let edit = host.clone();
            let delete = host.clone();
            let connect = host.clone();
            let endpoint = host_label(host);
            body = body.child(
                row()
                    .gap(px(8.))
                    .px(px(12.))
                    .h(px(60.))
                    .flex_none()
                    .rounded_lg()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(p.symbol(symbols::SERVER, 16.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(text(&name, 14., p.text).truncate())
                            .child(text(endpoint, 12., p.muted).truncate()),
                    )
                    .child(
                        p.icon_button(format!("ssh-edit-{name}"), PEN)
                            .tooltip(p.tip(self.t("编辑", "Edit")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.connection_editor =
                                    ConnectionEditor::edit_host(Some(edit.clone()));
                                cx.notify();
                            })),
                    )
                    .child(
                        p.icon_button(format!("ssh-delete-{name}"), TRASH)
                            .tooltip(p.tip(self.t("删除", "Delete")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.connection_editor.screen = Screen::Delete(delete.clone());
                                cx.notify();
                            })),
                    )
                    .child(
                        p.button(format!("ssh-connect-{name}"), self.t("连接", "Connect"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.connect_host(connect.clone(), cx)
                            })),
                    ),
            );
        }
        body
    }

    fn proxy_list(&self, p: Theme, cx: &Context<Self>) -> Div {
        let data = &self.prefs.connections;
        col().gap(px(8.)).children(
            std::iter::once(None)
                .chain(Tool::CLIS.map(Some))
                .map(|tool| {
                    let current = data.rule(tool);
                    let effective = tool.map_or(current, |t| data.effective(t));
                    let endpoint = match effective {
                        Proxy::Custom { url, .. } => url.as_str(),
                        Proxy::Direct => self.t("不使用系统代理", "No system proxy"),
                        Proxy::Inherit => self.t("系统环境变量", "System environment"),
                    };
                    let label = tool.map_or(self.t("全局配置", "Global"), Tool::label);
                    row()
                        .gap(px(8.))
                        .h(px(59.))
                        .px(px(14.))
                        .flex_none()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.panel))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(text(label, 14., p.text).font_weight(FontWeight::MEDIUM))
                                .child(text(endpoint, 12., p.sub).truncate()),
                        )
                        .child(p.badge(current.mode().label(self.lang())))
                        .child(
                            p.button(
                                format!("edit-proxy-{}", tool.map_or("global", |t| t.command())),
                                self.t("编辑", "Edit"),
                            )
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    ui.connection_editor = ConnectionEditor::edit_proxy(
                                        tool,
                                        ui.prefs.connections.rule(tool),
                                    );
                                    cx.notify();
                                },
                            )),
                        )
                }),
        )
    }

    pub(crate) fn connection_page(&self, p: Theme, cx: &Context<Self>) -> Div {
        let ssh = self.section == Section::Ssh;
        let (title, note) = if ssh {
            (self.t("SSH 主机","SSH hosts"),self.t(
                "使用系统 OpenSSH 在当前项目打开终端。认证在终端中完成，不保存密码。",
                "Connect in the current project using system OpenSSH. Authenticate in the terminal; passwords are not stored."))
        } else {
            (self.t("代理配置","Proxy"),self.t(
                "仅用于新 CLI 会话，Shell 不受影响。优先级：项目环境 → 项目代理 → CLI → 全局 → 系统环境。",
                "New CLI sessions only, not shells. Each variable follows project environment, project proxy, CLI, global, then system priority."))
        };
        let listing = matches!(self.connection_editor.screen, Screen::List);
        let content = if !listing {
            self.connection_form(p, cx)
        } else if ssh {
            self.host_list(p, cx)
        } else {
            self.proxy_list(p, cx)
        };
        col()
            .flex_1()
            .min_h_0()
            .child(self.settings_heading(title, note, p, cx))
            .child(
                col()
                    .id((
                        "connection-page",
                        self.section as usize * 2 + usize::from(listing),
                    ))
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .px(px(36.))
                    .py(px(20.))
                    .child(content.flex_none()),
            )
    }
}

fn card(p: Theme) -> Div {
    col()
        .gap(px(12.))
        .p(px(16.))
        .flex_none()
        .rounded_lg()
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
}

fn host_label(host: &Host) -> String {
    let user = if host.username.is_empty() {
        String::new()
    } else {
        format!("{}@", host.username)
    };
    format!("{user}{} · {}", host.host, host.port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_import_requires_review_and_rejects_unsupported_directives_atomically() {
        let mut saved = Connections::default();
        let lang = Language::English;
        for raw in [
            "Host *\nHostName localhost",
            "Host test\nHostName localhost\nInclude fixture",
            "Host test\nHostName localhost\nProxyCommand placeholder",
            "Host test\nHostName localhost\nPassword placeholder",
            "Host test\nHostName localhost\nPort 22\nPort 23",
            "Host test\nHostName localhost\nHost TEST\nHostName example.invalid",
        ] {
            assert!(saved.preview_hosts(raw, lang).is_err());
        }
        let input =
            "# demo\nHost a\nHostName example.invalid\nUser demo\nPort 2222\nHost b\nHostName ::1";
        let items = saved.preview_hosts(input, lang).unwrap();
        assert!(saved.hosts.is_empty());
        let draft = ConnectionEditor {
            screen: Screen::Import(items),
            ..Default::default()
        };
        draft.save(&mut saved, lang).unwrap();
        assert_eq!(saved.hosts.len(), 2);
        assert_eq!(
            saved.hosts[0].args().unwrap(),
            ["-p", "2222", "-l", "demo", "example.invalid"]
        );
        assert_eq!(saved.hosts[1].port, 22);
        assert!(draft.save(&mut saved, lang).is_err());
        assert_eq!(saved.hosts.len(), 2);
    }
}
