mod form;
pub(crate) mod provider;
mod remote;
use crate::{
    find::Line,
    model::{self, Project, Provider, Tool},
    terminal::{validate_launch, validate_target},
    workspace::Workspace,
};
use form::Picker;
pub(crate) use form::{sized_tool_icon, tool_icon};
use gpui::{ClipboardItem, Context, Keystroke, PathPromptOptions, ScrollHandle, prelude::*};
use provider::code::Code;
use std::{path::PathBuf, sync::Arc};

enum Draft {
    New,
    Project { id: u64, duplicate: bool },
    Folder(u64),
    Reference { tool: Tool, id: Option<u64> },
    Managed(Box<provider::Form>),
    Remote(Box<remote::RemoteForm>),
}

pub struct Editor {
    draft: Draft,
    fields: [Line; 3],
    startup: Code,
    environment: Code,
    index: usize,
    parent: Option<u64>,
    picker: Option<Picker>,
    highlight: usize,
    menu_scroll: ScrollHandle,
    form_scroll: ScrollHandle,
    shell: Option<Tool>,
    pub(crate) proxy: crate::connections::ProxyDraft,
    color: Option<u32>,
    tool: Option<Tool>,
    error: Option<String>,
    pending: Option<Arc<()>>,
}

impl Editor {
    fn new(draft: Draft, name: String, parent: Option<u64>, color: Option<u32>) -> Self {
        Self {
            draft,
            parent,
            color,
            tool: None,
            picker: None,
            shell: None,
            proxy: crate::connections::ProxyDraft::project(&Default::default()),
            highlight: 0,
            menu_scroll: Default::default(),
            form_scroll: Default::default(),
            fields: [Line::from_text(name), Line::default(), Line::default()],
            startup: Code::plain(""),
            environment: Code::plain("{}"),
            index: 0,
            error: None,
            pending: None,
        }
    }

    fn terminal(&self) -> bool {
        matches!(self.draft, Draft::New | Draft::Project { .. })
    }
    pub(crate) fn pending_proxy(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn focus_proxy(&mut self) {
        self.index = 5;
        self.picker = None;
        self.error = None;
    }
    fn startup_visible(&self) -> bool {
        self.terminal() && self.tool.is_none()
    }
    fn startup_cmd(&self) -> &str {
        if self.startup_visible() {
            self.startup.raw().trim()
        } else {
            ""
        }
    }
    fn cli_args(&self) -> &str {
        if self.tool.is_some() {
            self.fields[2].query.trim()
        } else {
            ""
        }
    }
    fn focus(&mut self, index: usize) {
        self.proxy.blur();
        self.index = index;
        self.picker = None;
        let row = match index {
            2 => 4,
            4 => 5,
            3 if self.tool.is_some()
                || self.startup_visible()
                || matches!(self.draft, Draft::Remote(_)) =>
            {
                6
            }
            3 => 5,
            n => n,
        };
        self.form_scroll.scroll_to_item(row);
    }
    pub fn insert(&mut self, text: &str) {
        self.dismiss_args();
        if self.pending.is_some() || self.picker.is_some() {
            return;
        }
        if let Draft::Managed(form) = &mut self.draft {
            self.error = form.insert(text).err().map(str::to_owned);
            return;
        }
        match self.index {
            5 => {
                self.proxy.insert(text);
            }
            3 => self.environment.insert(text),
            4 => self.startup.insert(text),
            i => self.fields[i].insert(text, [80, 2048, 2048][i]),
        }
        self.error = None;
    }

    // 历史参数只是输入框的候选，继续编辑时让位给文本。
    fn dismiss_args(&mut self) {
        if self.picker == Some(Picker::Args) {
            self.picker = None;
        }
    }

    // 目录检查和系统选择器都可能晚于 Esc 返回，不得更改后来打开的编辑器。
    fn waiting_for(&self, task: &Arc<()>) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|token| Arc::ptr_eq(token, task))
    }
}

impl Workspace {
    fn show_editor(&mut self, editor: Editor, cx: &mut Context<Self>) {
        self.reset_input();
        self.editor = Some(editor);
        cx.notify();
    }

    pub fn new_project(&mut self, parent: Option<u64>, cx: &mut Context<Self>) {
        self.new_project_at(parent, None, cx);
    }

    pub fn new_project_at(
        &mut self,
        parent: Option<u64>,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let mut editor = Editor::new(Draft::New, String::new(), parent, None);
        editor.index = if let Some(path) = path {
            editor.fields[1] = Line::from_text(path.display().to_string());
            0
        } else {
            1
        };
        self.show_editor(editor, cx);
    }

    pub fn edit_project(&mut self, id: u64, duplicate: bool, group: bool, cx: &mut Context<Self>) {
        if !self.require_local_project(id, cx) {
            return;
        }
        let Some(item) = self.prefs.project(id) else {
            return;
        };
        let mut name = item.name.clone();
        if duplicate {
            name.push_str(self.t("（副本）", " (copy)"));
        }
        let mut editor = Editor::new(
            Draft::Project { id, duplicate },
            name,
            item.parent,
            item.color,
        );
        let name_end = editor.fields[0].query.len();
        editor.fields[0].place_caret(name_end);
        editor.proxy = crate::connections::ProxyDraft::project(&item.proxy);
        editor.tool = item.tool.filter(|t| Tool::CLIS.contains(t));
        editor.shell = item
            .shell
            .or(item.tool.filter(|t| Tool::SHELLS.contains(t)));
        editor.fields[1] = Line::from_text(item.path.display().to_string());
        editor.fields[2] = Line::from_text(item.args.clone());
        editor.startup = Code::plain(&item.startup_cmd);
        editor.environment = Code::plain(if item.env.is_empty() { "{}" } else { &item.env });
        self.show_editor(editor, cx);
        if group {
            self.toggle_picker(Picker::Parent, cx);
        }
    }

    pub fn edit_folder(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(folder) = self.prefs.folder(id) else {
            return;
        };
        let editor = Editor::new(
            Draft::Folder(id),
            folder.name.clone(),
            folder.parent,
            folder.color,
        );
        self.show_editor(editor, cx);
    }

    pub fn edit_reference(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        let mut editor = Editor::new(
            Draft::Reference {
                tool: self.provider_tool,
                id,
            },
            String::new(),
            None,
            None,
        );
        if let Some(id) = id {
            let Some(provider) = self
                .prefs
                .providers
                .iter()
                .find(|p| p.id == id && p.managed.is_none())
            else {
                return;
            };
            editor.draft = Draft::Reference {
                tool: provider.tool,
                id: Some(id),
            };
            editor.fields[0] = Line::from_text(provider.name.clone());
            editor.fields[1] = Line::from_text(provider.target.clone());
        }
        self.show_editor(editor, cx);
    }

    fn browse_editor(&mut self, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        let lang = self.lang();
        let Some(editor) = &mut self.editor else {
            return;
        };
        if editor.pending.is_some() {
            return;
        }
        let dir = editor.terminal();
        let prompt = if dir {
            lang.t("选择工作目录", "Choose working directory")
        } else {
            lang.t("选择 Claude 设置 JSON", "Choose Claude settings JSON")
        };
        self.picking = true;
        let token = Arc::new(());
        editor.pending = Some(token.clone());
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !dir,
            directories: dir,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                if let Some(editor) = &mut ui.editor
                    && editor.waiting_for(&token)
                {
                    editor.pending = None;
                    match result {
                        Ok(Ok(Some(paths))) if !paths.is_empty() => {
                            editor.fields[1] = Line::from_text(paths[0].display().to_string());
                            editor.index = 0;
                            editor.error = None;
                        }
                        Ok(Ok(_)) => {}
                        _ => {
                            editor.error =
                                Some(lang.t("无法打开选择器", "Picker unavailable").into())
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn check_project(&mut self, mut editor: Editor, cx: &mut Context<Self>) {
        let path = PathBuf::from(editor.fields[1].query.trim());
        let args = editor.cli_args();
        let env = editor.environment.raw().trim();
        let invalid = if !path.is_absolute() && !crate::wsl::linux_input(&path) {
            Some((
                1,
                self.t(
                    "请选择或输入工作目录的绝对路径",
                    "Choose or enter an absolute folder path",
                )
                .to_owned(),
            ))
        } else if let Err(err) = validate_launch(args, "", self.lang()) {
            Some((2, err))
        } else if let Err(err) =
            crate::terminal::startup::validate(editor.startup_cmd(), self.lang())
        {
            Some((4, err.into()))
        } else if let Err(err) = validate_launch("", env, self.lang()) {
            Some((3, err))
        } else {
            None
        };
        if let Some((index, msg)) = invalid {
            editor.error = Some(msg);
            editor.focus(index);
            self.editor = Some(editor);
            cx.notify();
            return;
        }
        let proxy = match editor.proxy.project_rule() {
            Ok(rule) => rule,
            Err(_) => {
                editor.error = None;
                editor.picker = None;
                editor.form_scroll.scroll_to_top_of_item(
                    if editor.tool.is_some() || editor.startup_visible() {
                        8
                    } else {
                        7
                    },
                );
                self.editor = Some(editor);
                cx.notify();
                return;
            }
        };
        let token = Arc::new(());
        editor.pending = Some(token.clone());
        editor.picker = None;
        editor.error = None;
        self.editor = Some(editor);
        cx.notify();
        let check = cx.background_spawn(async move { model::project_input(&path) });
        cx.spawn(async move |this, cx| {
            let result = check.await;
            let _ = this.update(cx, |ui, cx| {
                if !ui.editor.as_ref().is_some_and(|e| e.waiting_for(&token)) {
                    return;
                }
                let Some(mut editor) = ui.editor.take() else {
                    return;
                };
                editor.pending = None;
                let result = match result {
                    Err(_) => {
                        editor.focus(1);
                        Err(ui
                            .t(
                                "工作目录不存在或不可访问",
                                "Folder not found or inaccessible",
                            )
                            .into())
                    }
                    Ok(path) => ui.save_project(&editor, path, proxy, cx),
                };
                if let Err(e) = result {
                    editor.error = Some(e);
                    ui.editor = Some(editor);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_project(
        &mut self,
        editor: &Editor,
        path: PathBuf,
        proxy: crate::connections::ProjectProxy,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if editor
            .parent
            .is_some_and(|id| self.prefs.folder(id).is_none())
        {
            return Err(self.t("父目录不存在", "Parent folder not found").into());
        }
        let missing = self.t("项目不存在", "Project not found");
        let mut item = match editor.draft {
            Draft::New => Project {
                id: self.prefs.allocate(),
                name: String::new(),
                path: path.clone(),
                parent: editor.parent,
                icon: None,
                color: None,
                pinned: false,
                tool: None,
                shell: None,
                ssh: None,
                proxy: Default::default(),
                args: String::new(),
                startup_cmd: String::new(),
                env: String::new(),
                codex: None,
                claude: None,
            },
            Draft::Project { id, duplicate } => {
                let mut item = self.prefs.project(id).cloned().ok_or(missing)?;
                if duplicate {
                    item.id = self.prefs.allocate();
                    item.pinned = false;
                } else {
                    if path != item.path && self.files.has_unsaved(Some(id)) {
                        return Err(self
                            .t(
                                "改路径前请先保存或放弃文件编辑",
                                "Save or discard file edits before changing the path",
                            )
                            .into());
                    }
                    if path != item.path
                        && self.tabs.iter().any(|tab| tab.project == id && tab.live())
                    {
                        return Err(self
                            .t(
                                "请先关闭此项目的运行中会话，再修改路径",
                                "Close this project's running sessions before changing its path",
                            )
                            .into());
                    }
                    if item.parent != editor.parent {
                        self.prefs
                            .move_node(id, editor.parent, None)
                            .map_err(|e| e.to_string())?;
                    }
                }
                item
            }
            _ => return Err(missing.into()),
        };
        let name = editor.fields[0].query.trim();
        item.name = if name.is_empty() {
            model::folder_name(&path)
        } else {
            name.to_owned()
        };
        item.path = path;
        item.color = editor.color;
        item.parent = editor.parent;
        item.shell = editor.shell;
        item.proxy = proxy;
        item.tool = editor.tool;
        item.args = editor.cli_args().to_owned();
        item.startup_cmd = editor.startup_cmd().to_owned();
        item.env = editor.environment.raw().trim().to_owned();
        let id = item.id;
        if let Draft::Project {
            duplicate: false, ..
        } = editor.draft
        {
            if self
                .prefs
                .project(id)
                .is_some_and(|old| old.path != item.path)
            {
                self.files.discard_project(id);
            }
            *self.prefs.project_mut(id).ok_or(missing)? = item;
            self.prefs.expand_ancestors(editor.parent);
            if self.project_id() == Some(id) {
                self.choose(id, cx)
            } else {
                self.save()
            }
            self.show(
                self.t(
                    "已保存，启动设置用于新会话",
                    "Saved. Launch settings apply to new sessions.",
                ),
                cx,
            );
        } else {
            self.prefs.order.push(id);
            self.prefs.projects.push(item);
            self.choose(id, cx);
            if matches!(editor.draft, Draft::New) {
                self.launch_project(cx);
            }
        }
        Ok(())
    }

    fn submit_editor(&mut self, cx: &mut Context<Self>) {
        if self.picking
            || !self.preedit.is_empty()
            || self.editor.as_ref().is_some_and(|e| e.pending.is_some())
        {
            return;
        }
        let Some(mut editor) = self.editor.take() else {
            return;
        };
        if editor.terminal() {
            self.check_project(editor, cx);
            return;
        }
        if matches!(editor.draft, Draft::Remote(_)) {
            self.submit_remote(editor, cx);
            return;
        }
        if let Err(error) = self.apply_edit(&editor, cx) {
            editor.error = Some(error);
            self.editor = Some(editor);
        }
        cx.notify();
    }

    fn apply_edit(&mut self, editor: &Editor, cx: &mut Context<Self>) -> Result<(), String> {
        if let Draft::Managed(form) = &editor.draft {
            return self.save_managed_form(form, cx);
        }
        let lang = self.lang();
        let name = editor.fields[0].query.trim().to_owned();
        if name.is_empty() {
            return Err(lang.t("请填写名称", "A name is required").into());
        }
        let missing = lang.t("此项已不存在", "This item no longer exists");
        match editor.draft {
            Draft::New | Draft::Project { .. } | Draft::Managed(_) | Draft::Remote(_) => {
                return Err(missing.into());
            }
            Draft::Folder(id) => {
                self.prefs
                    .edit_folder(id, name, editor.parent, editor.color)
                    .map_err(|err| err.to_string())?;
                self.prefs.expand_ancestors(editor.parent);
            }
            Draft::Reference { tool, id } => {
                if !self.provider_writable(cx) {
                    return Err(lang
                        .t("工作区不可写，未保存", "Workspace is not writable")
                        .into());
                }
                let target = editor.fields[1].query.trim().to_owned();
                if validate_target(tool, &target).is_err() {
                    return Err(if tool == Tool::Codex {
                        lang.t(
                            "Profile 限 1–64 位英文、数字、_、.、-，不可用 . 或 - 开头",
                            "Use 1–64 letters, digits, _, . or -; no initial dot or dash.",
                        )
                    } else {
                        lang.t(
                            "请指定本地 .json 绝对路径，避免命令特殊字符",
                            "Use an absolute .json path without shell metacharacters",
                        )
                    }
                    .into());
                }
                if self.prefs.providers.iter().any(|p| {
                    p.tool == tool && Some(p.id) != id && p.name.eq_ignore_ascii_case(&name)
                }) {
                    return Err(lang
                        .t("该工具已有同名供应商", "Provider name already in use")
                        .into());
                }
                if let Some(id) = id {
                    let previous = self
                        .prefs
                        .providers
                        .iter_mut()
                        .find(|p| p.id == id && p.tool == tool && p.managed.is_none())
                        .ok_or(missing)?;
                    previous.name = name;
                    previous.target = target;
                } else {
                    let id = self.prefs.allocate();
                    self.prefs.providers.push(Provider {
                        id,
                        tool,
                        name,
                        target,
                        managed: None,
                    });
                }
                self.save_provider_change(
                    lang.t("已保存配置引用。", "Reference saved.").into(),
                    cx,
                );
                return Ok(());
            }
        }
        self.save();
        Ok(())
    }

    pub fn editor_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let name = key.key.as_str();
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if matches!(editor.draft, Draft::Managed(_)) {
            self.managed_editor_key(key, cx);
            return;
        }
        if !matches!(name, "up" | "down" | "enter" | "tab" | "escape" | "f4")
            && let Some(editor) = &mut self.editor
        {
            editor.dismiss_args();
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if let Some(kind) = editor.picker {
            let options = self.editor_choices(editor, kind);
            let Some(e) = self.editor.as_mut() else {
                return;
            };
            let len = options.len();
            match name {
                "up" | "down" if len > 0 => {
                    e.highlight = if name == "up" {
                        (e.highlight + len - 1) % len
                    } else {
                        (e.highlight + 1) % len
                    };
                    e.menu_scroll.scroll_to_item(e.highlight);
                }
                "enter" => {
                    if let Some(option) = options.get(e.highlight) {
                        e.select(&option.value);
                    }
                }
                "tab" | "escape" | "f4" => e.picker = None,
                _ => return,
            }
            cx.notify();
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let terminal = editor.terminal();
        let saves = terminal || matches!(editor.draft, Draft::Remote(_));
        if saves && key.modifiers.control && name == "s" && editor.pending.is_none() {
            self.submit_editor(cx);
            return;
        }
        if editor.pending.is_none() {
            let handled = match editor.index {
                5 => editor.proxy.key(key, cx),
                3 => editor.environment.key(key, cx),
                4 => editor.startup.key(key, cx),
                _ => false,
            };
            if handled {
                editor.error = None;
                cx.notify();
                return;
            }
        }
        match name {
            "escape" => {
                let closed = match &mut editor.draft {
                    Draft::Remote(form) => form.close_browse(),
                    _ => false,
                };
                if !closed {
                    self.reset_input();
                }
            }
            _ if editor.pending.is_some() => return,
            "tab" => {
                let indices: &[usize] = match editor.draft {
                    Draft::New | Draft::Project { .. } if editor.tool.is_some() => &[0, 1, 2, 3],
                    Draft::New | Draft::Project { .. } if editor.startup_visible() => &[0, 1, 4, 3],
                    Draft::New | Draft::Project { .. } => &[0, 1, 3],
                    Draft::Folder(_) => &[0],
                    Draft::Reference { .. } => &[0, 1],
                    Draft::Remote(ref form) if form.has_tool() => &[0, 1, 2, 3],
                    Draft::Remote(_) => &[0, 1, 4, 3],
                    Draft::Managed(_) => return,
                };
                let current = indices.iter().position(|i| *i == editor.index).unwrap_or(0);
                let step = if key.modifiers.shift {
                    indices.len() - 1
                } else {
                    1
                };
                editor.focus(indices[(current + step) % indices.len()]);
            }
            "enter" => self.submit_editor(cx),
            "down" if terminal && key.modifiers.alt && editor.index == 2 => {
                self.toggle_picker(Picker::Args, cx)
            }
            "f4" if terminal => self.toggle_picker(Picker::Shell, cx),
            _ if editor.index >= 3 => return,
            "a" if key.modifiers.control => editor.fields[editor.index].select_all(),
            "c" if key.modifiers.control && editor.fields[editor.index].selected() => {
                let line = &editor.fields[editor.index];
                cx.write_to_clipboard(ClipboardItem::new_string(
                    line.query[line.selection()].to_owned(),
                ));
            }
            "v" if key.modifiers.control => self.paste(cx),
            _ => {
                editor.fields[editor.index].edit(name);
                editor.error = None;
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_draft_rejects_previous_picker_result_and_freezes_during_validation() {
        let old = Arc::new(());
        let current = Arc::new(());
        let mut editor = Editor::new(Draft::New, String::new(), None, None);
        editor.index = 1;
        editor.insert(r"C:\工作目录");
        editor.pending = Some(current.clone());
        assert!(!editor.waiting_for(&old));
        assert!(editor.waiting_for(&current));
        editor.insert("changed");
        assert_eq!(editor.fields[1].query, r"C:\工作目录");
        editor.pending = None;
        assert!(!editor.waiting_for(&current));
        editor.insert(" 2");
        assert_eq!(editor.fields[1].query, r"C:\工作目录 2");
    }
}
