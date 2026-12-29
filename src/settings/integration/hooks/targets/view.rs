use super::*;
use crate::find::{Caret, Input};
use crate::settings::controls::floating;
use Provider::*;
use gpui::{ClipboardItem, Keystroke, MouseButton, MouseDownEvent, ScrollHandle, div};
use std::time::Instant;

const PROVIDERS: [Provider; 11] = [
    DingTalk, Feishu, WeCom, Bark, PushPlus, WxPusher, ServerChan, Telegram, Ntfy, Gotify, Custom,
];

impl Provider {
    fn name(self) -> &'static str {
        match self {
            DingTalk => "DingTalk",
            Feishu => "Feishu",
            WeCom => "WeCom",
            Bark => "Bark",
            PushPlus => "PushPlus",
            WxPusher => "WxPusher",
            ServerChan => "ServerChan",
            Telegram => "Telegram",
            Ntfy => "ntfy",
            Gotify => "Gotify",
            Custom => "Custom HTTP",
        }
    }
    fn glyph(self) -> Div {
        let (symbol, color) = match self {
            DingTalk => ("钉", 0x438fff),
            Feishu => ("飞", 0x20aaff),
            WeCom => ("企", 0x1aad69),
            Bark => ("B", 0xff8a00),
            PushPlus => ("P+", 0x20b26b),
            WxPusher => ("Wx", 0x07c160),
            ServerChan => ("S", 0x478fed),
            Telegram => ("➤", 0x229ed9),
            Ntfy => ("N", 0x8867ff),
            Gotify => ("G", 0x7371ef),
            Custom => ("{}", 0x8793ae),
        };
        row()
            .size(px(20.))
            .flex_none()
            .rounded_md()
            .justify_center()
            .bg(gpui::rgba((color << 8) | 32))
            .child(text(symbol, 11., color).font_weight(FontWeight::BOLD))
    }
    fn config(self) -> Config {
        let mut c = Config::default();
        match self {
            Ntfy => {
                c.set("serverUrl", "https://ntfy.sh");
                c.set("authType", "none");
            }
            Bark => {
                c.set("serverUrl", "https://api.day.app");
                c.set("authType", "none");
            }
            PushPlus => c.set("template", "txt"),
            Custom => {
                c.set("method", "POST");
                c.set("bodyType", "json");
                c.set(
                    "jsonBody",
                    r#"{"title":"{{title}}","body":"{{body}}","event":"{{event}}"}"#,
                );
                c.set("textBody", "{{body}}");
            }
            _ => {}
        }
        c
    }
}
type Field = (&'static str, &'static str, &'static str);

fn fields(p: Provider, c: &Config) -> Vec<Field> {
    let mut fields = vec![("name", "名称", "Name"), ("provider", "平台", "Provider")];
    let url = ("webhookUrl", "Webhook 地址", "Webhook URL");
    let server = ("serverUrl", "服务地址", "Server URL");
    let app = ("appToken", "App Token", "App Token");
    let priority = ("priority", "优先级（可选）", "Priority (optional)");
    match p {
        DingTalk | Feishu => fields.extend([
            url,
            ("secret", "签名 Secret（可选）", "Signing secret (optional)"),
        ]),
        WeCom => fields.push(url),
        Bark => fields.extend([
            server,
            ("deviceKey", "设备 Key", "Device Key"),
            ("group", "分组（可选）", "Group (optional)"),
            ("sound", "声音（可选）", "Sound (optional)"),
            ("level", "级别（可选）", "Level (optional)"),
        ]),
        PushPlus => fields.extend([
            ("token", "Token", "Token"),
            ("template", "模板（可选）", "Template (optional)"),
            ("channel", "渠道（可选）", "Channel (optional)"),
            ("topic", "群组编码（可选）", "Topic (optional)"),
        ]),
        WxPusher => fields.extend([
            ("spt", "SPT（优先）", "SPT (preferred)"),
            app,
            ("uids", "UID 列表（逗号分隔）", "UIDs (CSV)"),
            ("topicIds", "主题 ID（逗号分隔）", "Topic IDs (CSV)"),
        ]),
        ServerChan => fields.push(("sendKey", "SendKey", "SendKey")),
        Telegram => fields.extend([
            ("botToken", "Bot Token", "Bot Token"),
            ("chatId", "Chat ID", "Chat ID"),
            ("messageThreadId", "线程 ID（可选）", "Thread ID (optional)"),
        ]),
        Ntfy => fields.extend([
            server,
            ("topic", "主题", "Topic"),
            priority,
            ("tags", "标签（可选）", "Tags (optional)"),
        ]),
        Gotify => fields.extend([server, app, priority]),
        Custom => {
            fields.extend([
                ("method", "请求方法", "Method"),
                ("url", "URL", "URL"),
                (
                    "query",
                    "Query 参数（每行 key=value）",
                    "Query (key=value per line)",
                ),
                (
                    "headers",
                    "Headers（每行 key=value）",
                    "Headers (key=value per line)",
                ),
            ]);
            if c.get("method") != "GET" {
                fields.push(("bodyType", "正文类型", "Body type"));
                fields.push(match c.get("bodyType") {
                    "form" => (
                        "formBody",
                        "表单（每行 key=value）",
                        "Form (key=value per line)",
                    ),
                    "text" => ("textBody", "文本正文", "Text body"),
                    _ => ("jsonBody", "JSON 正文", "JSON body"),
                });
            }
        }
    }
    if matches!(p, Bark | Ntfy) {
        fields.push(("authType", "认证方式", "Authentication"));
        match c.get("authType") {
            "basic" => fields.extend([
                ("basicUsername", "Basic 用户名", "Basic username"),
                ("basicPassword", "Basic 密码", "Basic password"),
            ]),
            "bearer" => fields.push(("authToken", "Bearer Token", "Bearer Token")),
            _ => {}
        }
    }
    fields
}

fn multiline(key: &str) -> bool {
    matches!(
        key,
        "query" | "headers" | "formBody" | "textBody" | "jsonBody"
    )
}
fn masked(key: &str, p: Provider) -> bool {
    matches!(
        key,
        "webhookUrl"
            | "secret"
            | "deviceKey"
            | "token"
            | "spt"
            | "appToken"
            | "sendKey"
            | "botToken"
            | "url"
            | "authToken"
            | "basicPassword"
            | "headers"
    ) || (key == "topic" && p == Ntfy)
}

struct Draft {
    target: Target,
    config: Config,
    active: Option<&'static str>,
    caret: Caret,
    scroll: ScrollHandle,
}

/// 替换选中内容；换下的凭据不留在旧缓冲区。
fn splice(value: &mut String, range: std::ops::Range<usize>, text: &str) {
    let mut next = String::with_capacity(value.len() - range.len() + text.len());
    next.push_str(&value[..range.start]);
    next.push_str(text);
    next.push_str(&value[range.end..]);
    value.zeroize();
    *value = next;
}

impl Draft {
    fn new(provider: Provider) -> Self {
        let target = Target {
            id: uuid::Uuid::new_v4().to_string(),
            name: provider.name().into(),
            provider,
            enabled: true,
            events: [false, false, true, true, true, true],
            sealed: String::new(),
        };
        Self {
            target,
            config: provider.config(),
            active: None,
            caret: Caret::default(),
            scroll: ScrollHandle::default(),
        }
    }
    fn value(&self, key: &str) -> &str {
        if key == "name" {
            &self.target.name
        } else {
            self.config.0.get(key).map_or("", String::as_str)
        }
    }
    fn focus(&mut self, key: &'static str) {
        self.active = Some(key);
        self.select_all();
    }
    fn select_all(&mut self) {
        if let Some(key) = self.active {
            self.caret.select_all(self.value(key).len());
        }
    }
    fn selected_text(&self) -> &str {
        let value = self.active.map_or("", |key| self.value(key));
        &value[self.caret.selection(value.len())]
    }
    fn edit(&mut self, key: &str, input: &str) {
        let Some(field) = self.active else { return };
        let value = if field == "name" {
            &mut self.target.name
        } else {
            self.config.0.entry(field.to_owned()).or_default()
        };
        let range = self.caret.selection(value.len());
        let at = self.caret.at(value.len());
        let prev = value[..at].char_indices().next_back().map_or(0, |(n, _)| n);
        let next = value[at..].chars().next().map_or(at, |c| at + c.len_utf8());
        let at = match key {
            "left" if !range.is_empty() => range.start,
            "right" if !range.is_empty() => range.end,
            "left" => prev,
            "right" => next,
            "home" => 0,
            "end" => value.len(),
            "backspace" | "delete" if !range.is_empty() => {
                splice(value, range.clone(), "");
                range.start
            }
            "backspace" => {
                value.drain(prev..at);
                prev
            }
            "delete" => {
                value.drain(at..next);
                at
            }
            "insert" => {
                let normalized = Zeroizing::new(input.replace("\r\n", "\n"));
                if normalized.is_empty()
                    || normalized
                        .chars()
                        .any(|c| c.is_control() && !(c == '\n' && multiline(field)))
                {
                    return;
                }
                let len = value.chars().count() - value[range.clone()].chars().count();
                if len + normalized.chars().count() > if field == "name" { 80 } else { 16384 } {
                    return;
                }
                splice(value, range.clone(), &normalized);
                range.start + normalized.len()
            }
            _ => return,
        };
        self.caret.place(at);
    }
    fn validated(&self) -> Option<Target> {
        let mut target = self.target.clone();
        if target.name.trim().is_empty() || !delivery::valid(&self.config, target.provider) {
            return None;
        }
        target.seal(&self.config)?;
        Some(target)
    }
}

#[derive(Default)]
pub(crate) struct HookEditor {
    add: Provider,
    dropdown: Option<&'static str>,
    draft: Option<Draft>,
    testing: Option<String>,
}

impl HookEditor {
    pub(crate) fn close(&mut self) {
        self.draft = None;
        self.dropdown = None;
    }
    fn change_provider(&mut self, add: bool, p: Provider) {
        if add {
            self.add = p
        } else if let Some(d) = self.draft.as_mut()
            && d.target.provider != p
        {
            d.target.provider = p;
            d.target.name = p.name().into();
            d.config = p.config();
            d.active = None;
        }
    }
}

impl Workspace {
    fn target_active(&self) -> bool {
        self.page == Page::Settings
            && self.section == Section::Hooks
            && self.prefs.appearance.notifications.expanded[1]
    }
    pub(crate) fn target_insert(&mut self, s: &str) -> bool {
        if self.target_active()
            && let Some(d) = &mut self.hook_editor.draft
            && d.active.is_some()
        {
            d.edit("insert", s);
            true
        } else {
            false
        }
    }
    pub(crate) fn target_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.target_active() {
            return false;
        }
        let key = k.key.as_str();
        if self.hook_editor.dropdown.is_some() && matches!(key, "escape" | "tab") {
            self.hook_editor.dropdown = None;
            cx.notify();
            return true;
        }
        let Some(d) = self.hook_editor.draft.as_mut() else {
            return false;
        };
        let Some(active) = d.active else { return false };
        match key {
            "escape" => d.active = None,
            "enter" if multiline(active) => d.edit("insert", "\n"),
            "enter" | "tab" => {
                let options: Vec<_> = fields(d.target.provider, &d.config)
                    .into_iter()
                    .map(|f| f.0)
                    .filter(|s| !matches!(*s, "provider" | "method" | "bodyType" | "authType"))
                    .collect();
                let index = options.iter().position(|&k| k == active).unwrap_or(0);
                let step = if k.modifiers.shift {
                    options.len() - 1
                } else {
                    1
                };
                d.focus(options[(index + step) % options.len()]);
            }
            "a" if k.modifiers.control => d.select_all(),
            "c" if k.modifiers.control
                && !masked(active, d.target.provider)
                && !d.selected_text().is_empty() =>
            {
                cx.write_to_clipboard(ClipboardItem::new_string(d.selected_text().to_owned()));
            }
            "v" if k.modifiers.control => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    d.edit("insert", &text);
                }
            }
            "left" | "right" | "home" | "end" | "backspace" | "delete" => d.edit(key, ""),
            _ => return k.modifiers.control || k.modifiers.alt,
        }
        self.preedit.clear();
        cx.notify();
        true
    }
    fn edit_target(&mut self, target: Option<Target>, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let draft = if let Some(target) = target {
            let Some(config) = target.open() else {
                self.show(
                    self.t(
                        "无法解密此目标，请使用原设备和账户并确认密钥可用。",
                        "Cannot decrypt this target. Check the original device, account and key.",
                    ),
                    cx,
                );
                return;
            };
            Draft {
                target,
                config,
                active: None,
                caret: Caret::default(),
                scroll: ScrollHandle::default(),
            }
        } else {
            Draft::new(self.hook_editor.add)
        };
        self.hook_editor.draft = Some(draft);
        self.hook_editor.dropdown = None;
        self.preferences.controls.blur();
        self.preedit.clear();
        cx.notify();
    }
    fn invalid_target(&mut self, cx: &mut Context<Self>) {
        self.show(
            self.t(
                "请检查名称、必填凭据、地址和参数格式，确认本机密钥保护可用。",
                "Check name, credentials, endpoint, parameters and local key protection.",
            ),
            cx,
        );
    }
    fn save_target(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let Some(t) = self.hook_editor.draft.as_ref().and_then(Draft::validated) else {
            self.invalid_target(cx);
            return;
        };
        let items = &mut self.prefs.appearance.notifications.targets.items;
        if let Some(item) = items.iter_mut().find(|v| v.id == t.id) {
            *item = t
        } else if items.len() < LIMIT {
            items.push(t)
        } else {
            return;
        }
        GENERATION.fetch_add(1, Ordering::Relaxed);
        self.hook_editor.close();
        self.preedit.clear();
        self.save_provider_change(self.t("通知目标已保存", "Target saved").into(), cx);
    }
    fn test_target(&mut self, t: Option<Target>, cx: &mut Context<Self>) {
        if self.hook_editor.testing.is_some() {
            return;
        }
        let Some(t) = t.or_else(|| self.hook_editor.draft.as_ref().and_then(Draft::validated))
        else {
            self.invalid_target(cx);
            return;
        };
        let id = t.id.clone();
        self.hook_editor.testing = Some(id.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let start = Instant::now();
            let ok = cx
                .background_executor()
                .spawn(async move {
                    delivery::send(&t, "CLI-Manager Test", 3, "demo-project", &|| true)
                })
                .await;
            let _ = this.update(cx, |ui, cx| {
                if ui.hook_editor.testing.as_ref() != Some(&id) {
                    return;
                }
                ui.hook_editor.testing = None;
                let result = if ok {
                    ui.t("测试已被接收", "Test accepted")
                } else {
                    ui.t(
                        "测试失败，请检查网络和目标配置",
                        "Test failed. Check network and settings",
                    )
                };
                ui.show(format!("{result} · {} ms", start.elapsed().as_millis()), cx);
            });
        })
        .detach();
    }
}

impl Workspace {
    fn target_picker(
        &self,
        key: &'static str,
        selected: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let open = self.hook_editor.dropdown == Some(key);
        let mut values: Vec<(&str, Option<Provider>)> = Vec::new();
        let choices: &[&str] = match key {
            "method" => &["POST", "GET"],
            "bodyType" => &["json", "form", "text"],
            "authType" => &["none", "bearer", "basic"],
            _ => &[],
        };
        if choices.is_empty() {
            values.extend(PROVIDERS.map(|p| (p.name(), Some(p))))
        } else {
            values.extend(choices.iter().map(|s| (*s, None)))
        }
        let current = values.iter().find(|v| v.0 == selected).and_then(|v| v.1);
        let toggle = p
            .button(format!("target-picker-{key}"), "")
            .w_full()
            .bg(rgb(p.bg))
            .when_some(current, |el, s| el.child(s.glyph()))
            .child(text(selected, 12., p.text).flex_1())
            .child(icon(DOWN, 13., p.muted))
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.hook_editor.dropdown = (!open).then_some(key);
                if let Some(d) = &mut ui.hook_editor.draft {
                    d.active = None
                }
                ui.preedit.clear();
                cx.notify();
            }));
        col().relative().child(toggle).when(open, |el| {
            let options = col()
                .id("target-options")
                .w(px(210.))
                .p(px(4.))
                .occlude()
                .bg(rgb(p.panel))
                .rounded_lg()
                .shadow_lg()
                .border_1()
                .border_color(rgb(p.line))
                .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                    ui.hook_editor.dropdown = None;
                    cx.notify()
                }))
                .children(values.into_iter().enumerate().map(|(i, (name, provider))| {
                    p.button(("target-option", i), "")
                        .border_0()
                        .h(px(27.))
                        .when_some(provider, |el, s| el.child(s.glyph()))
                        .child(text(name, 12., p.text).flex_1())
                        .when(name == selected, |el| {
                            el.bg(rgb(p.active)).child(icon(CHECK, 14., p.accent))
                        })
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.hook_editor.dropdown = None;
                            if let Some(s) = provider {
                                ui.hook_editor.change_provider(key == "add", s)
                            } else if let Some(d) = &mut ui.hook_editor.draft {
                                d.config.set(key, name)
                            }
                            cx.notify()
                        }))
                }));
            el.child(floating(options))
        })
    }

    fn target_field(&self, d: &Draft, (key, zh, en): Field, p: Theme, cx: &Context<Self>) -> Div {
        let field = col()
            .min_w_0()
            .flex_1()
            .gap(px(4.))
            .child(text(self.t(zh, en), 12., p.sub));
        if key == "provider" {
            return field.child(self.target_picker(key, d.target.provider.name(), p, cx));
        }
        if matches!(key, "method" | "authType" | "bodyType") {
            return field.child(self.target_picker(key, d.value(key), p, cx));
        }
        let active = d.active == Some(key);
        let multiline = multiline(key);
        let input = Input {
            text: d.value(key),
            caret: &d.caret,
            hint: "",
            preedit: &self.preedit,
            mask: masked(key, d.target.provider),
            active,
            bubble: false,
            size: 12.,
        };
        let control = col()
            .id(format!("target-input-{key}"))
            .w_full()
            .cursor_text()
            .h(px(if multiline { 80. } else { 32. }))
            .px(px(8.))
            .bg(rgb(p.bg))
            .rounded_md()
            .border_1()
            .border_color(rgb(if active { p.accent } else { p.line }))
            .map(|el| {
                if multiline {
                    el.py(px(6.))
                        .overflow_y_scroll()
                        .when(active, |el| el.track_scroll(&d.scroll))
                        .child(self.text_area(input, d.scroll.clone(), p, cx))
                } else {
                    el.overflow_hidden()
                        .child(self.text_input(input, p, cx).h_full())
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                    ui.preferences.controls.blur();
                    ui.hook_editor.dropdown = None;
                    if let Some(d) = ui.hook_editor.draft.as_mut()
                        && d.active != Some(key)
                    {
                        d.focus(key);
                        d.scroll = ScrollHandle::default();
                        d.caret.press(e.position);
                    }
                    ui.preedit.clear();
                    window.focus(&ui.focus, cx);
                    cx.notify();
                }),
            )
            .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                if let Some(d) = ui.hook_editor.draft.as_mut()
                    && d.active == Some(key)
                {
                    d.active = None;
                    ui.preedit.clear();
                    cx.notify();
                }
            }));
        field.child(control)
    }

    fn target_form(&self, d: &Draft, p: Theme, cx: &Context<Self>) -> Div {
        let fields = fields(d.target.provider, &d.config);
        let grid = |items: &[Field]| {
            col().gap(px(9.)).children(items.chunks(2).map(|chunk| {
                row()
                    .gap(px(10.))
                    .items_start()
                    .children(chunk.iter().map(|&f| self.target_field(d, f, p, cx)))
            }))
        };
        let events = row()
            .gap(px(11.))
            .flex_wrap()
            .children(EVENTS.iter().enumerate().map(|(i, &(_, zh, en, _))| {
                let on = d.target.events[i];
                row()
                    .id(("target-event", i))
                    .gap(px(5.))
                    .cursor_pointer()
                    .child(
                        row()
                            .size(px(15.))
                            .rounded_sm()
                            .justify_center()
                            .border_1()
                            .border_color(rgb(if on { p.primary } else { p.muted }))
                            .when(on, |el| {
                                el.bg(rgb(p.primary)).child(icon(CHECK, 12., p.on_primary))
                            }),
                    )
                    .child(text(self.t(zh, en), 12., p.sub))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(d) = &mut ui.hook_editor.draft {
                            d.target.events[i] = !on
                        }
                        cx.notify()
                    }))
            }));
        let variables = self.t(
            "变量：{{title}}、{{body}}、{{event}}、{{source}}、{{project}}（固定 CLI-Manager）、{{time}}、{{id}}。",
            "Variables: {{title}}, {{body}}, {{event}}, {{source}}, {{project}} (CLI-Manager), {{time}}, {{id}}."
        );
        let test_label = if self.hook_editor.testing.is_some() {
            "…"
        } else {
            self.t("发送测试", "Send test")
        };
        let actions = row()
            .justify_end()
            .gap(px(8.))
            .child(
                p.button("target-cancel", self.t("取消", "Cancel"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.hook_editor.close();
                        ui.preedit.clear();
                        cx.notify();
                    })),
            )
            .child(
                p.button("target-test-form", test_label)
                    .on_click(cx.listener(|ui, _, _, cx| ui.test_target(None, cx))),
            )
            .child(
                p.primary("target-save")
                    .h(px(32.))
                    .child(self.t("保存", "Save"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.save_target(cx))),
            );
        col()
            .gap(px(12.))
            .child(grid(&fields[..2]))
            .child(events)
            .child(div().h(px(1.)).bg(rgb(p.line)))
            .child(grid(&fields[2..]))
            .when(d.target.provider == Custom, |el| {
                el.child(text(variables, 12., p.muted))
            })
            .child(actions)
    }

    fn target_row(&self, index: usize, t: &Target, p: Theme, cx: &Context<Self>) -> Div {
        let editing = self
            .hook_editor
            .draft
            .as_ref()
            .filter(|d| d.target.id == t.id);
        let on = t.enabled;
        let summary = EVENTS
            .iter()
            .zip(t.events)
            .filter(|(_, on)| *on)
            .map(|(&(_, zh, en, _), _)| self.t(zh, en))
            .collect::<Vec<_>>()
            .join(" · ");
        let edit = t.clone();
        let test = t.clone();
        let header = row()
            .gap(px(8.))
            .child(self.preference_switch(
                ("target-enabled", index),
                on,
                p,
                move |ui, _| {
                    if let Some(t) = ui
                        .prefs
                        .appearance
                        .notifications
                        .targets
                        .items
                        .get_mut(index)
                    {
                        t.enabled = !on;
                        if let Some(d) = &mut ui.hook_editor.draft
                            && d.target.id == t.id
                        {
                            d.target.enabled = !on
                        }
                        GENERATION.fetch_add(1, Ordering::Relaxed);
                    }
                },
                cx,
            ))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(4.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(t.provider.glyph())
                            .child(
                                text(&t.name, 13., p.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .child(p.badge(t.provider.name())),
                    )
                    .child(text(summary, 11., p.muted).truncate()),
            )
            .child(
                p.icon_button(
                    ("target-expand", index),
                    if editing.is_some() { UP } else { DOWN },
                )
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if let Some(d) = &ui.hook_editor.draft {
                        if d.target.id == edit.id {
                            ui.hook_editor.close();
                            cx.notify()
                        } else {
                            ui.show(
                                ui.t(
                                    "请先保存或取消当前编辑。",
                                    "Save or cancel your edit first.",
                                ),
                                cx,
                            )
                        }
                    } else {
                        ui.edit_target(Some(edit.clone()), cx)
                    }
                })),
            )
            .when(editing.is_none(), |el| {
                el.child(
                    p.button(
                        ("target-test", index),
                        if self.hook_editor.testing.as_ref() == Some(&t.id) {
                            "…"
                        } else {
                            self.t("测试", "Test")
                        },
                    )
                    .h(px(27.))
                    .on_click(
                        cx.listener(move |ui, _, _, cx| ui.test_target(Some(test.clone()), cx)),
                    ),
                )
            })
            .child(
                p.icon_button(("target-remove", index), TRASH)
                    .tooltip(p.tip(self.t("删除通知目标", "Remove target")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if !ui.provider_writable(cx) {
                            return;
                        }
                        let items = &mut ui.prefs.appearance.notifications.targets.items;
                        if index < items.len() {
                            let removed = items.remove(index);
                            if ui
                                .hook_editor
                                .draft
                                .as_ref()
                                .is_some_and(|d| d.target.id == removed.id)
                            {
                                ui.hook_editor.close()
                            }
                            GENERATION.fetch_add(1, Ordering::Relaxed);
                            ui.save();
                            cx.notify();
                        }
                    })),
            );
        card(p)
            .child(header)
            .when_some(editing, |el, d| el.child(self.target_form(d, p, cx)))
    }

    pub(in crate::settings::integration::hooks) fn third_party_settings(
        &self,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let targets = &self.prefs.appearance.notifications.targets;
        let on = targets.enabled;
        let new = self
            .hook_editor
            .draft
            .as_ref()
            .filter(|d| d.target.sealed.is_empty());
        let add = self.hook_editor.add;
        let full = targets.items.len() >= LIMIT;
        let summary = self.t(
            "CLI-Manager 收到 Hook 后异步批量通知外部平台；只发送摘要和事件图标，不发送 Prompt、终端输出或绝对路径。",
            "Send only event icons and summaries asynchronously, never prompts, terminal output or absolute paths.",
        );
        let title = self.t("三方 Hook 通知", "Third-party Hook Notifications");
        let status = if on {
            self.t("已启用", "Enabled")
        } else {
            self.t("已暂停", "Paused")
        };
        let header = row()
            .gap(px(9.))
            .items_start()
            .child(icon(BELL, 18., p.accent))
            .child(description(title, summary, p))
            .child(p.badge(status).rounded_full().text_color(rgb(if on {
                p.green
            } else {
                p.muted
            })))
            .child(
                p.badge(format!("{}/{LIMIT}", targets.items.len()))
                    .rounded_full()
                    .text_color(rgb(p.blue)),
            )
            .child(self.preference_switch(
                "targets-enabled",
                on,
                p,
                move |ui, _| {
                    ui.prefs.appearance.notifications.targets.enabled = !on;
                    GENERATION.fetch_add(1, Ordering::Relaxed);
                },
                cx,
            ));
        let selector = col()
            .w(px(192.))
            .gap(px(5.))
            .child(text(self.t("通知方式", "Provider"), 12., p.text))
            .child(self.target_picker("add", add.name(), p, cx));
        let create = p
            .primary("target-add")
            .h(px(32.))
            .child(icon(ADD, 14., p.on_primary))
            .child(self.t("新增通知目标", "Add target"))
            .when(full, |el| el.opacity(0.45))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if full {
                    ui.show(ui.t("最多添加 20 个目标。", "Up to 20 targets."), cx)
                } else if ui.hook_editor.draft.is_some() {
                    ui.show(
                        ui.t(
                            "请先保存或取消当前编辑。",
                            "Save or cancel your edit first.",
                        ),
                        cx,
                    )
                } else {
                    ui.edit_target(None, cx)
                }
            }));
        let pause = self.t(
            "当前已暂停自动派发。已有通知目标和凭证会保留，需要时打开右上角开关即可恢复。",
            "Automatic delivery is paused. Targets and credentials are retained.",
        );
        let warning = self.t(
            "目标配置使用当前设备的账户密钥加密保存。HTTP 会明文传输凭证和摘要，请优先使用 HTTPS。",
            "Settings are encrypted for this account and device. HTTP exposes credentials and summaries; prefer HTTPS.",
        );
        let empty = self.t(
            "暂无第三方通知目标。",
            "No third-party notification targets yet.",
        );
        col()
            .gap(px(11.))
            .py(px(14.))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(header)
            .when(!on, |el| el.child(card(p).child(text(pause, 12., p.muted))))
            .child(row().items_end().gap(px(9.)).child(selector).child(create))
            .child(text(
                warning,
                12.,
                if p.light_surface() {
                    0x956017
                } else {
                    0xf0be68
                },
            ))
            .when_some(new, |el, d| {
                el.child(card(p).child(self.target_form(d, p, cx)))
            })
            .when(targets.items.is_empty() && new.is_none(), |el| {
                el.child(card(p).child(text(empty, 12., p.muted)))
            })
            .children(
                targets
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, t)| self.target_row(i, t, p, cx)),
            )
    }
}
fn card(p: Theme) -> Div {
    col()
        .gap(px(13.))
        .p(px(12.))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.rail))
        .rounded_lg()
}
