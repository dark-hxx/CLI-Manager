use super::{
    local::{Issue, MAX_BYTES, MAX_NAME, MAX_VALUE, Manifest, Server},
    mcp_json,
};
use crate::{
    find::Line,
    model::Language,
    settings::Section,
    style::{ADD, TRASH, Theme, col, row, text},
    workspace::{Page, Workspace},
};
use gpui::{ClipboardItem, Div, FontWeight, Keystroke, prelude::*, px, rgb};

pub(super) struct McpEditor {
    original: Option<(String, Server)>,
    fields: [Line; 3],
    json: Option<Line>,
    arguments: Option<Vec<Line>>,
    argument_scroll: gpui::ScrollHandle,
    focus: usize,
    error: Option<EditError>,
    preview: Option<String>,
    discard: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditError {
    Input,
    Required,
    Args,
    Json,
    Invalid,
    Conflict,
    Limit,
}

impl EditError {
    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Input => lang.t(
                "未插入内容。请使用单行，名称 ≤ 128 字节，命令 ≤ 1024 字节，参数 JSON ≤ 256 KiB。",
                "Not inserted. Use one line: name ≤ 128 bytes, command ≤ 1024 bytes, args JSON ≤ 256 KiB.",
            ),
            Self::Required => lang.t(
                "请填写名称和命令，名称首尾不能有空格。",
                "Name and command are required. No leading or trailing spaces in the name.",
            ),
            Self::Args => lang.t(
                "参数须为 JSON 字符串数组，或留空。",
                "Use a JSON array of strings for arguments, or leave blank.",
            ),
            Self::Json => lang.t(
                "请在 mcpServers 下填写一个有效定义。仅支持非敏感 command 和 args，不允许重复键。",
                "Provide exactly one valid mcpServers entry. Only non-sensitive command and args, without duplicate keys.",
            ),
            Self::Invalid => lang.t(
                "请检查敏感内容、URL 和控制字符。最多 64 个参数，每个不超过 1024 字节。",
                "Check for sensitive data, URLs or control characters. Max 64 arguments, 1024 bytes each.",
            ),
            Self::Conflict => lang.t(
                "名称已存在，或清单已变化。请换个名称或重新打开编辑器。",
                "Name already exists or the manifest changed. Rename or reopen the editor.",
            ),
            Self::Limit => lang.t(
                "本地 MCP 清单最多 128 项，JSON 不超过 256 KiB。",
                "The local MCP manifest is limited to 128 entries and 256 KiB of JSON.",
            ),
        }
    }
}

impl McpEditor {
    fn new(original: Option<(String, Server)>) -> Result<Self, Issue> {
        let fields = if let Some((name, server)) = &original {
            [
                name.clone(),
                server.command.clone(),
                serde_json::to_string(&server.args).map_err(|_| Issue::Invalid)?,
            ]
            .map(Line::from_text)
        } else {
            Default::default()
        };
        Ok(Self {
            original,
            fields,
            json: None,
            arguments: None,
            argument_scroll: Default::default(),
            focus: 0,
            error: None,
            preview: None,
            discard: false,
        })
    }

    fn focus(&mut self, index: usize) {
        if index >= self.field_count() {
            return;
        }
        self.focus = index;
        if self.arguments.is_some() && index >= 2 {
            self.argument_scroll.scroll_to_item(index - 2);
        }
        let field = self.active_line();
        field.all = !field.query.is_empty();
    }

    fn field_count(&self) -> usize {
        self.arguments
            .as_ref()
            .map_or(self.fields.len(), |args| 2 + args.len())
    }

    pub(super) fn dirty(&self) -> bool {
        if self.original.is_some() {
            return self.entry().ok().as_ref() != self.original.as_ref();
        }
        self.json
            .as_ref()
            .is_some_and(|line| !line.query.is_empty())
            || self.fields.iter().any(|line| !line.query.is_empty())
            || self.arguments.as_ref().is_some_and(|args| !args.is_empty())
    }

    fn toggle_arguments(&mut self) -> Result<(), EditError> {
        if let Some(args) = &self.arguments {
            let values: Vec<_> = args.iter().map(|line| line.query.as_str()).collect();
            self.fields[2] =
                Line::from_text(serde_json::to_string(&values).map_err(|_| EditError::Args)?);
            self.arguments = None;
            self.focus(2);
        } else {
            let values: Vec<String> = if self.fields[2].query.trim().is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(&self.fields[2].query).map_err(|_| EditError::Args)?
            };
            if values.len() > 64
                || values
                    .iter()
                    .any(|v| v.len() > MAX_VALUE || v.chars().any(char::is_control))
            {
                return Err(EditError::Invalid);
            }
            self.arguments = Some(values.into_iter().map(Line::from_text).collect());
            self.focus(0);
        }
        Ok(())
    }

    fn change_argument(&mut self, remove: Option<usize>) {
        let Some(args) = &mut self.arguments else {
            return;
        };
        let focus = if let Some(index) = remove {
            if index >= args.len() {
                return;
            }
            args.remove(index);
            (2 + index).min(1 + args.len())
        } else {
            if args.len() >= 64 {
                self.error = Some(EditError::Invalid);
                return;
            }
            args.push(Line::default());
            1 + args.len()
        };
        self.error = None;
        self.focus(focus);
    }

    fn insert(&mut self, input: &str) {
        if self.preview.is_some() || self.discard {
            return;
        }
        if self.json.is_some() && input.contains(['\r', '\n', '\t']) {
            // 多行粘贴按原 JSON 验证后再压成一行，不能简单移除换行或通过 Value 覆盖重名键。
            let Ok(entry) = Self::parse_one(input) else {
                self.error = Some(EditError::Json);
                return;
            };
            let Some(line) = &mut self.json else { return };
            if !line.all && !line.query.is_empty() {
                self.error = Some(EditError::Input);
                return;
            }
            *line = Line::from_text(Self::encode(entry));
            self.error = None;
            return;
        }
        let max = if self.json.is_some() {
            MAX_BYTES
        } else if self.arguments.is_some() && self.focus >= 2 {
            MAX_VALUE
        } else {
            [MAX_NAME, MAX_VALUE, MAX_BYTES][self.focus]
        };
        let field = self.active_line();
        let used = if field.all { 0 } else { field.query.len() };
        if input.len() > max.saturating_sub(used) || input.chars().any(char::is_control) {
            self.error = Some(EditError::Input);
            return;
        }
        field.insert(input, max);
        self.error = None;
    }

    fn active_line(&mut self) -> &mut Line {
        if let Some(line) = &mut self.json {
            return line;
        }
        if self.focus >= 2
            && let Some(args) = &mut self.arguments
        {
            return &mut args[self.focus - 2];
        }
        &mut self.fields[self.focus]
    }

    fn parse_one(text: &str) -> Result<(String, Server), EditError> {
        let manifest = Manifest::from_json(text.as_bytes()).map_err(|_| EditError::Json)?;
        if manifest.servers.len() != 1 {
            return Err(EditError::Json);
        }
        manifest.servers.into_iter().next().ok_or(EditError::Json)
    }

    fn encode(entry: (String, Server)) -> String {
        serde_json::json!({"mcpServers":{(entry.0):entry.1}}).to_string()
    }

    fn switch_view(&mut self) -> Result<(), EditError> {
        if let Some(line) = &self.json {
            if line.query.is_empty() && self.dirty() {
                return Err(EditError::Json);
            }
            if !line.query.is_empty() {
                let (name, server) = Self::parse_one(&line.query)?;
                let args = serde_json::to_string(&server.args).map_err(|_| EditError::Json)?;
                if self.arguments.is_some() {
                    self.arguments = Some(server.args.into_iter().map(Line::from_text).collect());
                }
                self.fields = [name, server.command, args].map(Line::from_text);
            }
            self.json = None;
            self.focus(0);
        } else {
            let text = if self.fields.iter().all(|l| l.query.is_empty())
                && self.arguments.as_ref().is_none_or(Vec::is_empty)
            {
                String::new()
            } else {
                let entry = self.entry()?;
                let encoded = Self::encode(entry);
                Self::parse_one(&encoded)?;
                encoded
            };
            self.json = Some(Line::from_text(text));
        }
        Ok(())
    }

    fn entry(&self) -> Result<(String, Server), EditError> {
        if let Some(error @ (EditError::Input | EditError::Json)) = self.error {
            return Err(error);
        }
        if let Some(line) = &self.json {
            return Self::parse_one(&line.query);
        }
        let [name, command, args] = self.fields.each_ref().map(|line| line.query.as_str());
        if name.trim().is_empty() || name.trim() != name || command.trim().is_empty() {
            return Err(EditError::Required);
        }
        let server = Server {
            command: command.to_owned(),
            args: if let Some(lines) = &self.arguments {
                lines.iter().map(|line| line.query.clone()).collect()
            } else if args.trim().is_empty() {
                Vec::new()
            } else {
                serde_json::from_str(args).map_err(|_| EditError::Args)?
            },
        };
        Ok((name.to_owned(), server))
    }

    fn candidate(&self, current: &Manifest) -> Result<(Manifest, String), EditError> {
        let (name, server) = self.entry()?;
        current
            .edited(self.original.as_ref(), &name, server)
            .map_err(|issue| match issue {
                Issue::Conflict => EditError::Conflict,
                Issue::Limit => EditError::Limit,
                _ => EditError::Invalid,
            })
    }

    fn review(&mut self, current: &Manifest) {
        match self.candidate(current) {
            Ok((_, json)) => {
                self.preview = Some(json);
                self.error = None;
            }
            Err(issue) => self.error = Some(issue),
        }
    }

    fn confirm(&mut self, current: &mut Manifest) -> bool {
        let Some(reviewed) = self.preview.take() else {
            return false;
        };
        // 确认时重新校验整份清单，既不覆盖已变化的条目，也不写入与预览不同的内容。
        match self.candidate(current) {
            Ok((next, json)) if json == reviewed => {
                *current = next;
                return true;
            }
            Ok(_) => self.error = Some(EditError::Conflict),
            Err(issue) => self.error = Some(issue),
        }
        false
    }
}

impl Workspace {
    fn on_mcp_page(&self) -> bool {
        self.page == Page::Settings
            && self.section == Section::Extensions
            && !self.extensions.skills
            && !self.extensions.delivery.open
            && !self.extensions.busy
            && !self.picking
    }

    pub(super) fn open_mcp_editor(&mut self, name: Option<&str>, cx: &mut Context<Self>) {
        if !self.on_mcp_page() {
            return;
        }
        let original = if let Some(name) = name {
            let Some(server) = self.prefs.extensions.mcp.servers.get(name) else {
                self.show(EditError::Conflict.label(self.lang()), cx);
                return;
            };
            Some((name.to_owned(), server.clone()))
        } else {
            None
        };
        match McpEditor::new(original) {
            Ok(mut editor) => {
                self.preedit.clear();
                self.extensions.searching = false;
                self.extensions.preview = None;
                editor.error = editor.toggle_arguments().err();
                self.extensions.editor = Some(editor);
                cx.notify();
            }
            Err(issue) => self.extension_error(issue, cx),
        }
    }

    fn back_from_mcp(&mut self, cx: &mut Context<Self>) {
        self.preedit.clear();
        if let Some(editor) = &mut self.extensions.editor
            && editor.preview.take().is_none()
        {
            if editor.discard {
                editor.discard = false;
            } else if editor.dirty() {
                editor.discard = true;
            } else {
                self.extensions.editor = None;
            }
        }
        cx.notify();
    }

    fn review_mcp(&mut self, cx: &mut Context<Self>) {
        if self.preedit.is_empty()
            && let Some(editor) = &mut self.extensions.editor
        {
            editor.review(&self.prefs.extensions.mcp);
            cx.notify();
        }
    }

    fn confirm_mcp(&mut self, cx: &mut Context<Self>) {
        if self.on_mcp_page()
            && self.provider_writable(cx)
            && let Some(editor) = &mut self.extensions.editor
        {
            if editor.confirm(&mut self.prefs.extensions.mcp) {
                if let Some((old, _)) = &editor.original
                    && let Ok((name, _)) = editor.entry()
                    && old != &name
                {
                    self.prefs.extensions.change_key(old, Some(&name));
                }
                self.extensions.selected = None;
                self.extensions.editor = None;
                self.extensions.delivery.mcp_checks.clear();
                self.extensions.query = Default::default();
                self.save_provider_change(
                    self.t(
                        "已保存到 CLI-Manager 本地清单",
                        "Saved to the local CLI-Manager manifest",
                    )
                    .into(),
                    cx,
                );
            }
            cx.notify();
        }
    }

    pub(crate) fn extension_insert(&mut self, input: &str) -> bool {
        if let Some(dialog) = &mut self.extensions.github {
            dialog.insert(input, self.prefs.lang);
            return true;
        }
        if self.page == Page::Settings
            && self.section == Section::Extensions
            && self.extensions.searching
            && !self.extensions.delivery.open
            && !self.extensions.busy
            && !self.picking
        {
            self.extensions.query.insert(input, 128);
            return true;
        }
        if self.on_mcp_page()
            && let Some(editor) = &mut self.extensions.editor
        {
            editor.insert(input);
            return true;
        }
        false
    }

    pub(crate) fn extension_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.extensions.native.review.is_some() {
            if key.key == "escape" {
                self.extensions.native.review = None;
                cx.notify();
            }
            return true;
        }
        if self.extensions.leave.is_some() || self.extensions.native.writing {
            if !self.extensions.busy && key.key == "escape" {
                self.extensions.leave = None;
                cx.notify();
            }
            return true;
        }
        if self.extensions.github.is_some() {
            return self.github_key(key, cx);
        }
        if self.extensions.delivery.open
            && self.page == Page::Settings
            && self.section == Section::Extensions
        {
            if !self.extensions.busy && self.deployment_picker_key(key.key.as_str(), cx) {
                return true;
            }
            if key.key == "escape" && !self.extensions.busy {
                self.extensions.delivery.back();
                cx.notify();
                return true;
            }
            if !self.extensions.busy
                && !self.picking
                && self.extensions.delivery.review.is_none()
                && key.modifiers.control
                && !key.modifiers.alt
                && !key.modifiers.shift
            {
                match key.key.as_str() {
                    "a" => self.select_all_mcp(cx),
                    "s" => self.preview_selected_mcp(cx),
                    _ => return false,
                }
                return true;
            }
            return self.extensions.busy && key.key == "escape";
        }
        if self.page == Page::Settings
            && self.section == Section::Extensions
            && !self.extensions.busy
            && !self.picking
            && self.extensions.preview.is_none()
            && self.extensions.editor.is_none()
            && self.library_key(key, cx)
        {
            return true;
        }
        if !self.on_mcp_page() {
            return false;
        }
        let name = key.key.as_str();
        let ctrl = key.modifiers.control && !key.modifiers.alt;
        let Some(editor) = &mut self.extensions.editor else {
            match name {
                "n" if ctrl && !key.modifiers.shift && self.extensions.preview.is_none() => {
                    self.open_mcp_editor(None, cx);
                }
                "escape" if self.extensions.preview.is_some() => {
                    self.extensions.preview = None;
                    cx.notify();
                }
                _ => return false,
            }
            return true;
        };
        let reviewing = editor.preview.is_some();
        match name {
            "escape" => self.back_from_mcp(cx),
            _ if editor.discard => return true,
            "enter" if reviewing => self.confirm_mcp(cx),
            _ if reviewing => return ctrl || name == "tab",
            "s" if ctrl => self.review_mcp(cx),
            "tab" if editor.json.is_some() => return true,
            "tab" => {
                self.preedit.clear();
                let count = editor.field_count();
                let step = if key.modifiers.shift { count - 1 } else { 1 };
                editor.focus((editor.focus + step) % count);
            }
            "v" if ctrl => self.paste(cx),
            _ => {
                let field = editor.active_line();
                match name {
                    "a" if ctrl => field.all = !field.query.is_empty(),
                    "c" if ctrl && field.all => {
                        cx.write_to_clipboard(ClipboardItem::new_string(field.query.clone()))
                    }
                    "left" | "right" | "home" | "end" => field.edit(name),
                    "backspace" | "delete" => {
                        field.edit(name);
                        editor.error = None;
                    }
                    _ => return ctrl || name == "enter",
                }
            }
        }
        cx.notify();
        true
    }

    fn mcp_input(
        &self,
        index: usize,
        line: &Line,
        focused: bool,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let blank = line.query.is_empty();
        let field = if focused {
            self.line_field(line, hint, p, cx)
        } else {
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
                        if blank { hint } else { &line.query },
                        13.,
                        if blank { p.muted } else { p.text },
                    )
                    .min_w_0()
                    .truncate(),
                )
        };
        field
            .id(("mcp-field", index))
            .cursor_text()
            .on_click(cx.listener(move |ui, _, window, cx| {
                window.focus(&ui.focus, cx);
                if let Some(editor) = &mut ui.extensions.editor
                    && editor.focus != index
                {
                    ui.preedit.clear();
                    editor.focus(index);
                    cx.notify();
                }
            }))
    }

    pub(super) fn mcp_form(&self, editor: &McpEditor, p: Theme, cx: &Context<Self>) -> Div {
        if editor.discard {
            return col()
                .gap(px(12.))
                .p(px(16.))
                .flex_none()
                .rounded_lg()
                .bg(rgb(p.rail))
                .child(text(
                    self.t("放弃尚未保存的 MCP 修改？", "Discard unsaved MCP changes?"),
                    15.,
                    p.text,
                ))
                .child(
                    row()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            p.button("continue-mcp", self.t("继续编辑", "Keep editing"))
                                .on_click(cx.listener(|ui, _, _, cx| ui.back_from_mcp(cx))),
                        )
                        .child(
                            p.button("discard-mcp", self.t("放弃修改", "Discard"))
                                .text_color(rgb(p.red))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.extensions.editor = None;
                                    cx.notify();
                                })),
                        ),
                );
        }
        let reviewing = editor.preview.is_some();
        let title = if reviewing {
            self.t(
                "保存前请确认清单不含密钥",
                "Check for credentials before saving",
            )
        } else if editor.original.is_some() {
            self.t("编辑 MCP", "Edit MCP")
        } else {
            self.t("新增 MCP", "Add MCP")
        };
        let mut panel = col()
            .flex_none()
            .gap(px(12.))
            .bg(rgb(p.rail))
            .border_1()
            .border_color(rgb(p.line))
            .rounded_lg()
            .p(px(16.))
            .child(text(title, 15., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(self.t(
                "目标：CLI-Manager 本地清单。不安装或执行命令，不修改 CLI 配置。",
                "Target: CLI-Manager local manifest. Nothing is installed or run. CLI settings stay unchanged.",
            ), 12., p.sub));
        if let Some(json) = &editor.preview {
            panel = panel.child(mcp_json(json, p));
        } else {
            let json = editor.json.is_some();
            panel = panel.child(
                row()
                    .gap(px(4.))
                    .p(px(3.))
                    .rounded_lg()
                    .bg(rgb(p.bg))
                    .children([(false, self.t("表单", "Form")), (true, "JSON")].map(
                        |(raw, label)| {
                            p.button(("mcp-view", raw as usize), label)
                                .flex_1()
                                .when(raw == json, |el| {
                                    el.bg(rgb(p.active)).text_color(rgb(p.accent))
                                })
                                .when(raw != json, |el| {
                                    el.on_click(cx.listener(|ui, _, _, cx| {
                                        if ui.preedit.is_empty()
                                            && let Some(editor) = &mut ui.extensions.editor
                                        {
                                            editor.error = editor.switch_view().err();
                                            cx.notify();
                                        }
                                    }))
                                })
                        },
                    )),
            );
            if let Some(line) = &editor.json {
                panel=panel.child(text(self.t(
                    "只编辑一项。可粘贴多行 JSON，校验通过后自动压为单行。","Edit one server. Pasted multiline JSON is validated before compacting."
                ),12.,p.sub))
                    .child(self.line_field(line,r#"{"mcpServers":{"demo":{"command":"node","args":[]}}}"#,p,cx)
                        .font_family(self.prefs.appearance.mono_font().to_owned()).flex_none().w_full());
            } else {
                for (index, (label, hint)) in [
                    (self.t("名称", "Name"), "demo"),
                    (self.t("命令", "Command"), "node"),
                ]
                .into_iter()
                .enumerate()
                {
                    panel = panel.child(
                        row()
                            .gap(px(10.))
                            .flex_none()
                            .child(text(label, 13., p.sub).w(px(92.)).flex_none())
                            .child(self.mcp_input(
                                index,
                                &editor.fields[index],
                                editor.focus == index,
                                hint,
                                p,
                                cx,
                            )),
                    );
                }
                let rows = editor.arguments.as_ref();
                panel = panel.child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(
                            text(self.t("参数", "Arguments"), 13., p.text)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(
                            p.button(
                                "mcp-argument-mode",
                                if rows.is_some() {
                                    self.t("数组 JSON", "JSON array")
                                } else {
                                    self.t("逐项编辑", "Edit rows")
                                },
                            )
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if ui.preedit.is_empty()
                                    && let Some(editor) = &mut ui.extensions.editor
                                {
                                    editor.error = editor.toggle_arguments().err();
                                    cx.notify();
                                }
                            })),
                        )
                        .when_some(rows, |el, args| {
                            el.child(
                                p.button("mcp-argument-add", "")
                                    .child(p.home(ADD, 14., p.sub))
                                    .child(self.t("添加参数", "Add argument"))
                                    .when(args.len() >= 64, |el| el.opacity(0.5).cursor_default())
                                    .when(args.len() < 64, |el| {
                                        el.on_click(cx.listener(|ui, _, _, cx| {
                                            if let Some(editor) = &mut ui.extensions.editor {
                                                ui.preedit.clear();
                                                editor.change_argument(None);
                                                cx.notify();
                                            }
                                        }))
                                    }),
                            )
                        }),
                );
                if let Some(args) = rows {
                    if !args.is_empty() {
                        panel = panel.child(
                            col()
                                .id("mcp-argument-list")
                                .max_h(px(160.))
                                .overflow_y_scroll()
                                .track_scroll(&editor.argument_scroll)
                                .gap(px(6.))
                                .children(args.iter().enumerate().map(|(index, line)| {
                                    row()
                                        .gap(px(7.))
                                        .flex_none()
                                        .child(
                                            text(format!("{}", index + 1), 12., p.muted).w(px(22.)),
                                        )
                                        .child(self.mcp_input(
                                            index + 2,
                                            line,
                                            editor.focus == index + 2,
                                            self.t("空字符串", "Empty string"),
                                            p,
                                            cx,
                                        ))
                                        .child(
                                            p.icon_button(("remove-argument", index), TRASH)
                                                .tooltip(
                                                    p.tip(self.t("移除参数", "Remove argument")),
                                                )
                                                .on_click(cx.listener(move |ui, _, _, cx| {
                                                    if let Some(editor) = &mut ui.extensions.editor
                                                    {
                                                        ui.preedit.clear();
                                                        editor.change_argument(Some(index));
                                                        cx.notify();
                                                    }
                                                })),
                                        )
                                })),
                        );
                    }
                } else {
                    panel = panel.child(row().flex_none().child(self.mcp_input(
                        2,
                        &editor.fields[2],
                        editor.focus == 2,
                        r#"["local demo.js","--mode","read"]"#,
                        p,
                        cx,
                    )));
                }
                let hint = if rows.is_some() {
                    self.t(
                        "每行是一个完整参数，空行会保留为空字符串。不要填写密钥或认证信息。",
                        "Each row is a single argument, including empty strings. Never enter credentials.",
                    )
                } else {
                    self.t(
                        "请输入 JSON 字符串数组，或留空。不要填写密钥或认证信息。",
                        "Use a JSON array of strings or leave blank. Never enter credentials.",
                    )
                };
                panel = panel.child(text(hint, 12., p.sub));
            }
        }
        let (back, submit, shortcut) = if reviewing {
            (
                self.t("返回编辑", "Back to edit"),
                self.t("确认保存", "Confirm save"),
                "Enter",
            )
        } else {
            (
                self.t("取消", "Cancel"),
                self.t("校验并预览", "Validate & preview"),
                "Ctrl+S",
            )
        };
        panel
            .when_some(editor.error, |el, error| {
                el.child(text(error.label(self.lang()), 13., p.red))
            })
            .child(
                row()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        p.button("back-mcp", back)
                            .tooltip(p.tip("Esc"))
                            .on_click(cx.listener(|ui, _, _, cx| ui.back_from_mcp(cx))),
                    )
                    .child(
                        p.primary(if reviewing { "save-mcp" } else { "review-mcp" })
                            .h(px(32.))
                            .text_size(px(13.))
                            .child(submit)
                            .tooltip(p.tip(shortcut))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if reviewing {
                                    ui.confirm_mcp(cx);
                                } else {
                                    ui.review_mcp(cx);
                                }
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::{Extensions, Library};

    fn draft(name: &str, args: &str) -> McpEditor {
        let mut editor = McpEditor::new(None).unwrap();
        for (index, value) in [name, "node", args].into_iter().enumerate() {
            editor.focus(index);
            editor.insert(value);
        }
        editor
    }

    fn edit(current: &Manifest, name: &str) -> McpEditor {
        McpEditor::new(Some((name.into(), current.servers[name].clone()))).unwrap()
    }

    #[test]
    fn only_reviewed_local_definitions_can_be_saved_and_exported() -> anyhow::Result<()> {
        let mut library = Library::default();
        let mut editor = draft("本地 demo", r#"["local demo.js","a\"b","C:\\测试",""]"#);
        assert!(!editor.confirm(&mut library.mcp));
        editor.review(&library.mcp);
        let reviewed = editor.preview.clone().unwrap();
        assert!(library.mcp.servers.is_empty());
        editor.insert("ignored while reviewing");
        assert!(editor.confirm(&mut library.mcp));
        assert_eq!(
            library.mcp.servers["本地 demo"].args,
            ["local demo.js", "a\"b", "C:\\测试", ""]
        );
        assert!(!editor.confirm(&mut library.mcp));
        let reloaded: Library = serde_json::from_slice(&serde_json::to_vec(&library)?)?;
        assert!(reloaded.valid());
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("edited.json");
        reloaded.mcp.export(&path).unwrap();
        assert_eq!(Manifest::read(&path).unwrap().preview().unwrap(), reviewed);
        Ok(())
    }

    #[test]
    fn rename_preserves_other_entries_and_never_overwrites_a_conflict() {
        let mut current = Manifest::default();
        for name in ["first", "second"] {
            let mut editor = draft(name, "");
            editor.review(&current);
            assert!(editor.confirm(&mut current));
        }
        let before = current.preview().unwrap();
        let mut duplicate = draft("second", "");
        duplicate.review(&current);
        assert_eq!(duplicate.error, Some(EditError::Conflict));
        let mut editor = edit(&current, "first");
        editor.insert("second");
        editor.review(&current);
        assert_eq!(editor.error, Some(EditError::Conflict));
        assert!(!editor.confirm(&mut current));
        assert_eq!(current.preview().unwrap(), before);
        editor.focus(0);
        editor.insert("renamed");
        editor.focus(1);
        editor.insert("local");
        editor.review(&current);
        assert!(editor.confirm(&mut current));
        assert!(!current.servers.contains_key("first"));
        assert_eq!(current.servers["renamed"].command, "local");
        assert_eq!(current.servers["second"].command, "node");
        assert!(current.servers["renamed"].args.is_empty());
    }

    #[test]
    fn stale_target_or_changed_manifest_requires_another_review() {
        let mut current = Manifest::default();
        let mut first = draft("first", r#"["a b"]"#);
        first.review(&current);
        assert!(first.confirm(&mut current));
        let mut changed = edit(&current, "first");
        let mut stale = edit(&current, "first");
        changed.focus(1);
        changed.insert("updated");
        changed.review(&current);
        assert!(changed.confirm(&mut current));
        assert_eq!(current.servers["first"].args, ["a b"]);
        stale.review(&current);
        assert_eq!(stale.error, Some(EditError::Conflict));
        let mut second = draft("second", "");
        second.review(&current);
        current.servers.remove("first");
        assert!(!second.confirm(&mut current));
        assert_eq!(second.error, Some(EditError::Conflict));
        assert!(current.servers.is_empty());
    }

    #[test]
    fn malformed_sensitive_and_oversized_input_never_produces_a_preview() {
        let mut current = Manifest::default();
        for (args, error) in [
            ("not json", EditError::Args),
            ("[1]", EditError::Args),
            (r#"["--api-key"]"#, EditError::Invalid),
            (r#"["a\nb"]"#, EditError::Invalid),
            (r#"["https://example.invalid"]"#, EditError::Invalid),
            (
                &serde_json::to_string(&vec!["arg"; 65]).unwrap(),
                EditError::Invalid,
            ),
        ] {
            let mut editor = draft("demo", args);
            editor.review(&current);
            assert_eq!(editor.error, Some(error));
            assert!(editor.preview.is_none());
            assert!(!editor.confirm(&mut current));
        }
        let mut editor = draft("demo", "");
        editor.focus(0);
        editor.insert(&"名".repeat(43));
        assert_eq!(editor.fields[0].query, "demo");
        editor.review(&current);
        assert_eq!(editor.error, Some(EditError::Input));
        editor.insert("new");
        current.servers = (0..128)
            .map(|index| {
                (
                    index.to_string(),
                    Server {
                        command: "node".into(),
                        args: vec![],
                    },
                )
            })
            .collect();
        editor.review(&current);
        assert_eq!(editor.error, Some(EditError::Limit));
        assert!(!editor.confirm(&mut current));
        assert_eq!(current.servers.len(), 128);
    }

    #[test]
    fn arguments_round_trip_between_rows_json_and_review_without_running() {
        let mut model = Manifest::default();
        let mut editor = draft("local", r#"["one","two","空 格",""]"#);
        editor.toggle_arguments().unwrap();
        editor.change_argument(Some(1));
        assert_eq!(editor.active_line().query, "空 格");
        editor.change_argument(None);
        editor.insert(r#"D:\work dir\file"#);
        let before = editor.entry().unwrap();
        assert_eq!(before.1.args, ["one", "空 格", "", r#"D:\work dir\file"#]);
        editor.toggle_arguments().unwrap();
        assert_eq!(editor.entry().unwrap(), before);
        editor.toggle_arguments().unwrap();
        editor.switch_view().unwrap();
        assert_eq!(editor.entry().unwrap(), before);
        editor.insert("{\n\"mcpServers\": {\"renamed\": {\"command\": \"node\", \"args\":[\"a b\", \"\"]}}\n}");
        editor.switch_view().unwrap();
        assert_eq!(editor.arguments.as_ref().unwrap().len(), 2);
        assert_eq!(editor.entry().unwrap().1.args, ["a b", ""]);
        editor.review(&model);
        assert!(model.servers.is_empty());
        assert!(editor.confirm(&mut model));
        assert_eq!(model.servers["renamed"].args, ["a b", ""]);
    }

    #[test]
    fn raw_editor_requires_exactly_one_named_non_sensitive_definition() {
        for input in [
            r#"{"mcpServers":{}}"#,
            r#"{"mcpServers":{"demo":{"command":"app"},"other":{"command":"node"}}}"#,
            r#"{"mcpServers":{"demo":{"command":"app"},"demo":{"command":"node"}}}"#,
            r#"{"mcpServers":{"demo":{"command":"app","command":"node"}}}"#,
            r#"{"mcpServers":{"demo":["app",[]]}}"#,
            r#"{"mcpServers":{"demo":{"command":"app","args":["--token"]}}}"#,
            r#"{"mcpServers":{"demo":{"url":"https://example.invalid"}}}"#,
        ] {
            let mut editor = McpEditor::new(None).unwrap();
            editor.switch_view().unwrap();
            editor.insert(input);
            assert_eq!(editor.switch_view(), Err(EditError::Json));
            assert_eq!(editor.active_line().query, input);
            editor.review(&Manifest::default());
            assert!(editor.preview.is_none());
        }
    }

    #[test]
    fn failed_multiline_paste_does_not_reuse_the_previous_valid_input() {
        let mut editor = draft("local", "[]");
        editor.switch_view().unwrap();
        let previous = editor.active_line().query.clone();
        editor
            .insert("{\n\"mcpServers\": {\"x\": {\"command\": \"app\", \"command\": \"bad\"}}\n}");
        assert_eq!(editor.active_line().query, previous);
        editor.review(&Manifest::default());
        assert!(editor.preview.is_none());
        assert_eq!(editor.error, Some(EditError::Json));
    }

    #[test]
    fn leaving_the_page_discards_the_draft_but_keeps_the_io_guard() {
        let mut state = Extensions {
            busy: true,
            editor: Some(draft("demo", "")),
            ..Default::default()
        };
        state.blur();
        assert!(state.editor.is_none());
        assert!(state.busy);
    }
}
