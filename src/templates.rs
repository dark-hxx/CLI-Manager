//! 只保存用户显式创建的单行模板，不读取或记录终端历史。
mod picker;
mod quick;
pub(crate) use quick::QuickTarget;
#[cfg(test)]
mod tests;
mod view;

use crate::{
    find::Line,
    keys,
    model::{Language, Project, Settings, Tool},
    settings::Section,
    style::*,
    workspace::{Page, Tab, Workspace},
};
use alacritty_terminal::term::TermMode;
use gpui::{
    ClipboardItem, Div, FontWeight, Keystroke, MouseButton, ScrollStrategy,
    UniformListScrollHandle, div, prelude::*, px, relative, rgb, uniform_list,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub id: u64,
    pub project: Option<u64>,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub description: String,
}

fn single_line(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

impl Template {
    pub fn valid(&self) -> bool {
        self.id > 0 && self.content_valid()
    }

    fn content_valid(&self) -> bool {
        !self.name.trim().is_empty()
            && (!self.command.trim().is_empty()
                || self.project.is_none() && self.command.is_empty())
            && [
                (Field::Name, &self.name),
                (Field::Command, &self.command),
                (Field::Description, &self.description),
            ]
            .into_iter()
            .all(|(field, value)| single_line(value) && value.chars().count() <= field.limit())
    }

    fn visible_to(&self, project: Option<u64>) -> bool {
        self.project.is_none() || self.project == project
    }

    // Management searches all projects. Use and expansion are scope-checked separately.
    fn matches(&self, query: &str, prefs: &Settings) -> bool {
        query.is_empty()
            || [&self.name, &self.command, &self.description]
                .iter()
                .any(|text| text.to_lowercase().contains(query))
            || self
                .project
                .and_then(|id| prefs.project(id))
                .is_some_and(|p| p.name.to_lowercase().contains(query))
    }

    fn preview(&self, prefs: &Settings) -> Result<String, &'static str> {
        let scope = self.project.or(prefs.last).and_then(|id| prefs.project(id));
        self.expand(scope, prefs.lang)
    }

    fn expand(&self, project: Option<&Project>, lang: Language) -> Result<String, &'static str> {
        let missing = lang.t("请先选择适用的项目", "Select a matching project first");
        if !self.visible_to(project.map(|p| p.id)) {
            return Err(missing);
        }
        // 允许先创建全局模板，但描述永远不是可复制或填入的命令。
        if self.command.trim().is_empty() {
            return Err(lang.t("尚未填写命令", "No command yet"));
        }
        if self.name.trim().is_empty() {
            return Err(lang.t("请填写模板名称", "Enter a template name"));
        }
        let invalid = lang.t(
            "命令过长或含换行、控制字符",
            "Command too long or contains control characters or line breaks",
        );
        if !self.content_valid() {
            return Err(invalid);
        }
        // 单次扫描原始命令。变量值中的 $、空格、引号等不二次解析，也不代替用户选择 Shell 转义。
        let mut parts = self.command.split('$');
        let mut out = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            if let Some(tail) = part.strip_prefix("{projectPath}") {
                out.push_str(project.ok_or(missing)?.path.to_str().ok_or(invalid)?);
                out.push_str(tail);
            } else if let Some(tail) = part.strip_prefix("{projectName}") {
                out.push_str(&project.ok_or(missing)?.name);
                out.push_str(tail);
            } else {
                out.push('$');
                out.push_str(part);
            }
            if out.len() > 16 * 1024 {
                return Err(invalid);
            }
        }
        if !single_line(&out) || out.trim().is_empty() {
            return Err(invalid);
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Search,
    Name,
    Command,
    Description,
}

impl Field {
    fn limit(self) -> usize {
        match self {
            Self::Search => 128,
            Self::Name => 80,
            Self::Command => 4096,
            Self::Description => 256,
        }
    }
}

#[derive(Clone, Copy)]
enum Pending {
    Discard(Option<Key>),
    Delete(Key),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Scope,
    Project,
    Shell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Saved(u64),
    Session { tab: u64, id: u64 },
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Global,
    Project,
    Session,
}

impl Filter {
    fn includes(self, key: Key, item: &Template) -> bool {
        match key {
            _ if self == Self::All => true,
            Key::Session { .. } => self == Self::Session,
            Key::Saved(_) if item.project.is_some() => self == Self::Project,
            Key::Saved(_) => self == Self::Global,
        }
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    #[default]
    Global,
    Project(Option<u64>),
    Session {
        tab: u64,
        project: u64,
    },
}

impl Scope {
    fn project(self) -> Option<u64> {
        match self {
            Self::Global => None,
            Self::Project(id) => id,
            Self::Session { project, .. } => Some(project),
        }
    }

    fn tab(self) -> Option<u64> {
        if let Self::Session { tab, .. } = self {
            Some(tab)
        } else {
            None
        }
    }

    fn label(self, lang: Language) -> &'static str {
        match self {
            Self::Global => lang.t("全局", "Global"),
            Self::Project(_) => lang.t("项目", "Project"),
            Self::Session { .. } => lang.t("会话", "Session"),
        }
    }

    fn available(self, active: Option<u64>) -> bool {
        match self {
            Self::Global => true,
            Self::Project(id) => id.is_some(),
            Self::Session { tab, .. } => Some(tab) == active,
        }
    }
}

// 会话模板随标签实例销毁，不进入 Settings、写线程或备份。ID 与持久库分开分配。
#[derive(Default)]
struct SessionLibrary {
    next: u64,
    items: Vec<(u64, Template)>,
}

#[derive(Default)]
pub struct Templates {
    lines: [Line; 4],
    filter: Filter,
    search_cursor: Option<Key>,
    list_scroll: gpui::ScrollHandle,
    focus: Option<Field>,
    id: Option<Key>,
    scope: Scope,
    local: SessionLibrary,
    opened_from: Option<u64>,
    shell: Option<u64>,
    picker: Option<Picker>,
    highlighted: Option<picker::Value>,
    form_scroll: gpui::ScrollHandle,
    picker_scroll: UniformListScrollHandle,
    pending: Option<Pending>,
    error: Option<&'static str>,
}

impl Templates {
    fn accepts_shell(&self, current: Option<u64>, project: u64, tool: Tool) -> bool {
        current == Some(project)
            && self.scope.project().is_none_or(|id| id == project)
            && tool.is_shell()
    }

    fn change_scope(&mut self, scope: Scope) {
        if self.id.is_none() {
            self.scope = scope;
            self.shell = scope.tab();
        }
        self.focus(None);
    }

    pub(crate) fn drop_tab(&mut self, id: u64) {
        self.local.items.retain(|(tab, _)| *tab != id);
    }

    pub(crate) fn drop_project(&mut self, id: u64) {
        self.local
            .items
            .retain(|(_, item)| item.project != Some(id));
    }

    pub fn blur(&mut self) {
        *self = Self {
            local: std::mem::take(&mut self.local),
            ..Default::default()
        };
    }

    fn focus(&mut self, field: Option<Field>) {
        if field != Some(Field::Search) {
            self.search_cursor = None;
        }
        if let Some(f) = field.filter(|f| *f != Field::Search) {
            // 表单滚动区从名称开始；窄窗用 Tab 时把当前输入行带入视口。
            self.form_scroll.scroll_to_item(f as usize - 1);
        }
        self.focus = field;
        self.picker = None;
        self.pending = None;
        self.error = None;
    }

    fn value(&self, field: Field) -> &str {
        &self.lines[field as usize].query
    }

    fn reset_results(&mut self) {
        self.search_cursor = None;
        self.list_scroll.scroll_to_item(0);
    }

    fn insert(&mut self, field: Field, text: &str, lang: Language) {
        let line = &mut self.lines[field as usize];
        let used = if line.all {
            0
        } else {
            line.query.chars().count()
        };
        if !single_line(text) {
            self.error = Some(lang.t(
                "只接受单行文本，不能包含换行或控制字符。",
                "Use a single line without control characters.",
            ));
        } else if text.chars().count() + used > field.limit() {
            self.error = Some(lang.t("内容过长，未插入。", "Text too long. Nothing inserted."));
        } else {
            line.insert(text, field.limit());
            if field == Field::Search {
                self.reset_results();
            }
            self.error = None;
        }
    }

    fn entries<'a>(
        &'a self,
        prefs: &'a Settings,
        active: Option<u64>,
    ) -> impl Iterator<Item = (Key, &'a Template)> {
        prefs.templates.iter().map(|t| (Key::Saved(t.id), t)).chain(
            self.local
                .items
                .iter()
                .filter(move |(tab, _)| Some(*tab) == active)
                .map(|(tab, t)| {
                    (
                        Key::Session {
                            tab: *tab,
                            id: t.id,
                        },
                        t,
                    )
                }),
        )
    }

    fn saved<'a>(&'a self, prefs: &'a Settings) -> Option<&'a Template> {
        if self.opened_from != prefs.last {
            return None;
        }
        let id = self.id?;
        self.entries(prefs, self.scope.tab())
            .find(|(key, _)| *key == id)
            .map(|(_, t)| t)
    }

    fn dirty(&self, prefs: &Settings) -> bool {
        if let Some(t) = self.saved(prefs) {
            self.scope.project() != t.project
                || self.value(Field::Name) != t.name
                || self.value(Field::Command) != t.command
                || self.value(Field::Description) != t.description
        } else {
            self.scope != Scope::Global || self.lines[1..].iter().any(|line| !line.query.is_empty())
        }
    }

    fn select(&mut self, id: Option<Key>, prefs: &Settings) {
        let search = std::mem::take(&mut self.lines[Field::Search as usize]);
        let filter = self.filter;
        let scroll = std::mem::take(&mut self.list_scroll);
        self.blur();
        self.opened_from = prefs.last;
        self.lines[Field::Search as usize] = search;
        self.filter = filter;
        self.list_scroll = scroll;
        let Some(key) = id else { return };
        let tab = match key {
            Key::Saved(_) => None,
            Key::Session { tab, .. } => Some(tab),
        };
        let Some(item) = self
            .entries(prefs, tab)
            .find(|(k, _)| *k == key)
            .map(|(_, t)| t.clone())
        else {
            return;
        };
        self.id = id;
        self.scope = match (item.project, tab) {
            (Some(project), Some(tab)) => Scope::Session { tab, project },
            (Some(id), None) => Scope::Project(Some(id)),
            _ => Scope::Global,
        };
        self.shell = tab;
        self.lines[Field::Name as usize] = Line::from_text(item.name);
        self.lines[Field::Command as usize] = Line::from_text(item.command);
        self.lines[Field::Description as usize] = Line::from_text(item.description);
    }

    fn draft(&self) -> Template {
        let command = self.value(Field::Command);
        Template {
            id: 0,
            name: self.value(Field::Name).trim().to_owned(),
            command: if command.trim().is_empty() {
                String::new()
            } else {
                command.to_owned()
            },
            description: self.value(Field::Description).trim().to_owned(),
            project: self.scope.project(),
        }
    }

    fn save_to(&mut self, prefs: &mut Settings, active: Option<u64>) -> Result<(), &'static str> {
        let lang = prefs.lang;
        let missing = lang.t(
            "模板、项目或会话已失效",
            "Template, project or session unavailable",
        );
        let session = self.scope.tab();
        if !self.scope.available(active)
            || self
                .scope
                .project()
                .is_some_and(|id| prefs.project(id).is_none())
            || session.is_some() && self.scope.project() != prefs.last
            || self.id.is_some()
                && self
                    .saved(prefs)
                    .is_none_or(|old| old.project != self.scope.project())
        {
            return Err(missing);
        }
        let mut entry = self.draft();
        if entry.name.is_empty() {
            return Err(lang.t("请填写模板名称", "Enter a template name"));
        }
        if !entry.content_valid() {
            return Err(lang.t("请填写有效的单行命令", "Enter a valid single-line command"));
        }
        if self.entries(prefs, session).any(|(key, t)| {
            Some(key) != self.id
                && matches!(key, Key::Session { .. }) == session.is_some()
                && t.project == entry.project
                && t.name.eq_ignore_ascii_case(&entry.name)
        }) {
            return Err(lang.t(
                "此作用域内已存在同名模板",
                "Name already used in this scope",
            ));
        }
        match (self.id, session) {
            (Some(Key::Session { tab, id }), Some(current)) if tab == current => {
                let (_, old) = self
                    .local
                    .items
                    .iter_mut()
                    .find(|(owner, t)| *owner == tab && t.id == id)
                    .ok_or(missing)?;
                entry.id = id;
                *old = entry;
            }
            (None, Some(tab)) => {
                self.local.next += 1;
                entry.id = self.local.next;
                self.id = Some(Key::Session { tab, id: entry.id });
                self.local.items.push((tab, entry));
            }
            (Some(Key::Saved(id)), None) => {
                let old = prefs
                    .templates
                    .iter_mut()
                    .find(|t| t.id == id)
                    .ok_or(missing)?;
                entry.id = id;
                *old = entry;
            }
            (None, None) => {
                entry.id = prefs.allocate();
                self.id = Some(Key::Saved(entry.id));
                prefs.templates.push(entry);
            }
            _ => return Err(missing),
        }
        self.lines[Field::Search as usize] = Line::default();
        let shell = self.shell;
        self.select(self.id, prefs);
        self.shell = shell;
        if let Some(key) = self.id
            && self
                .saved(prefs)
                .is_some_and(|t| !self.filter.includes(key, t))
        {
            self.filter = Filter::All;
        }
        Ok(())
    }

    fn delete(&mut self, key: Key, prefs: &mut Settings) -> bool {
        if self.id != Some(key) || self.saved(prefs).is_none() {
            return false;
        }
        match key {
            Key::Saved(id) => prefs.templates.retain(|t| t.id != id),
            Key::Session { tab, id } => self
                .local
                .items
                .retain(|(owner, t)| *owner != tab || t.id != id),
        }
        self.select(None, prefs);
        true
    }
}

impl Workspace {
    // 设置页没有终端输入焦点；使用布局中真正选中的活动标签，而不是最近打开的标签。
    fn template_session(&self) -> Option<u64> {
        let layout = self.current()?;
        let id = layout.focus.filter(|id| layout.visible(*id))?;
        self.tab(id)
            .filter(|t| {
                Some(t.project) == self.project_id() && t.session().is_some_and(|s| !s.done())
            })
            .map(|t| t.id)
    }

    fn matching_templates(&self) -> Vec<(Key, &Template)> {
        let query = self.templates.value(Field::Search).trim().to_lowercase();
        let mut items: Vec<_> = self
            .templates
            .entries(&self.prefs, self.template_session())
            .filter(|(key, item)| self.templates.filter.includes(*key, item))
            .filter(|(key, item)| {
                item.matches(&query, &self.prefs)
                    || self
                        .template_label(*key, item)
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        items.sort_by(|(a, x), (b, y)| {
            matches!(a, Key::Session { .. })
                .cmp(&matches!(b, Key::Session { .. }))
                .then_with(|| x.name.cmp(&y.name))
        });
        items
    }

    fn template_label(&self, key: Key, item: &Template) -> String {
        if matches!(key, Key::Session { .. }) {
            return self.t("会话", "Session").to_owned();
        }
        item.project
            .and_then(|id| self.prefs.project(id))
            .map(|project| format!("{}: {}", self.t("项目", "Project"), project.name))
            .unwrap_or_else(|| self.t("全局", "Global").into())
    }

    fn in_templates(&self) -> bool {
        self.page == Page::Settings && self.section == Section::Templates
    }

    pub fn template_editing(&self) -> bool {
        (self.in_templates() || self.quick_target().is_some()) && self.templates.focus.is_some()
    }

    pub fn template_insert(&mut self, text: &str) -> bool {
        if !self.template_editing() {
            return false;
        }
        if let Some(field) = self.templates.focus {
            self.templates.insert(field, text, self.lang());
        }
        true
    }

    fn select_template(&mut self, id: Option<Key>, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.templates.focus(None);
        if self.templates.dirty(&self.prefs) {
            self.templates.pending = Some(Pending::Discard(id));
        } else {
            self.templates.select(id, &self.prefs);
            if id.is_none() {
                self.templates.focus(Some(Field::Name));
            }
        }
        cx.notify();
    }

    fn confirm_template(&mut self, cx: &mut Context<Self>) {
        match self.templates.pending.take() {
            Some(Pending::Delete(id)) => {
                let local = matches!(id, Key::Session { .. });
                if (local || self.provider_writable(cx))
                    && self.templates.delete(id, &mut self.prefs)
                {
                    if local {
                        self.show(self.t("会话模板已删除", "Session template deleted"), cx);
                    } else {
                        self.save_provider_change(
                            self.t("模板已删除", "Template deleted").into(),
                            cx,
                        );
                    }
                }
            }
            Some(Pending::Discard(next)) => {
                self.templates.select(next, &self.prefs);
                if next.is_none() {
                    self.templates.focus(Some(Field::Name));
                }
            }
            None => {}
        }
        cx.notify();
    }

    fn save_template(&mut self, cx: &mut Context<Self>) {
        let local = self.templates.scope.tab().is_some();
        if !self.preedit.is_empty()
            || self.templates.pending.is_some()
            || !self.templates.dirty(&self.prefs)
            || !local && !self.provider_writable(cx)
        {
            return;
        }
        let creating = self.templates.id.is_none();
        let active = self.template_session();
        match self.templates.save_to(&mut self.prefs, active) {
            Ok(()) => {
                if let Some(index) = self
                    .matching_templates()
                    .iter()
                    .position(|(key, _)| Some(*key) == self.templates.id)
                {
                    self.templates.list_scroll.scroll_to_item(index);
                }
                if local {
                    self.show(
                        self.t(
                            "会话模板已保存，仅当前会话可用",
                            "Saved for this session only",
                        ),
                        cx,
                    );
                } else {
                    self.save_provider_change(self.t("模板已保存", "Template saved").into(), cx);
                }
                if creating {
                    self.templates.select(None, &self.prefs);
                    self.templates.focus(Some(Field::Name));
                }
            }
            Err(error) => self.templates.error = Some(error),
        }
        cx.notify();
    }

    pub fn template_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.in_templates() {
            return false;
        }
        let ctrl = key.modifiers.control && !key.modifiers.shift && !key.modifiers.alt;
        let name = key.key.as_str();
        let field = self.templates.focus;
        match name {
            "escape" if self.templates.pending.is_some() || self.templates.picker.is_some() => {
                self.templates.focus(None);
            }
            _ if self.templates.pending.is_some() => return true,
            _ if let Some(picker) = self.templates.picker => {
                self.template_picker_key(picker, name);
            }
            "down" if key.modifiers.alt => self.open_template_picker(Picker::Scope),
            "f4" if matches!(self.templates.scope, Scope::Project(_))
                && self.templates.id.is_none() =>
            {
                self.open_template_picker(Picker::Project)
            }
            "f4" if self.templates.id.is_some() && !self.templates.dirty(&self.prefs) => {
                self.open_template_picker(Picker::Shell)
            }
            "f4" => self.open_template_picker(Picker::Scope),
            "escape" if field.is_some() => {
                if field == Some(Field::Search) {
                    self.templates.lines[Field::Search as usize] = Line::default();
                    self.templates.reset_results();
                }
                self.templates.focus(None);
            }
            "s" if ctrl => self.save_template(cx),
            "n" if ctrl => self.select_template(None, cx),
            "f" if ctrl => {
                self.templates.focus(Some(Field::Search));
                let line = &mut self.templates.lines[Field::Search as usize];
                line.all = !line.query.is_empty();
            }
            "up" | "down" | "enter" if field == Some(Field::Search) => {
                let items = self.matching_templates();
                let current = items
                    .iter()
                    .position(|(key, _)| Some(*key) == self.templates.search_cursor);
                let last = items.len().saturating_sub(1);
                let next = match name {
                    "up" => current.map_or(last, |index| index.saturating_sub(1)),
                    "down" => current.map_or(0, |index| (index + 1).min(last)),
                    _ => current.unwrap_or(0),
                };
                if let Some(&(key, _)) = items.get(next) {
                    if name == "enter" {
                        self.select_template(Some(key), cx);
                    } else {
                        self.templates.search_cursor = Some(key);
                        self.templates.list_scroll.scroll_to_item(next);
                    }
                }
            }
            "enter" if field.is_some() => self.save_template(cx),
            "tab" => {
                let fields = [
                    Field::Search,
                    Field::Name,
                    Field::Command,
                    Field::Description,
                ];
                let step = if key.modifiers.shift { 3 } else { 1 };
                let next = field.map_or(0, |f| (f as usize + step) % fields.len());
                self.templates.focus(Some(fields[next]));
            }
            _ => {
                let Some(field) = field else {
                    return false;
                };
                let line = &mut self.templates.lines[field as usize];
                match name {
                    "a" if ctrl => line.all = !line.query.is_empty(),
                    "c" if ctrl && line.all => {
                        cx.write_to_clipboard(ClipboardItem::new_string(line.query.clone()));
                    }
                    "v" if ctrl => self.paste(cx),
                    "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                        line.edit(name);
                        if field == Field::Search && matches!(name, "backspace" | "delete") {
                            self.templates.reset_results();
                        }
                        self.templates.error = None;
                    }
                    _ => return key.modifiers.control,
                }
            }
        }
        cx.notify();
        true
    }

    fn compatible_shell(&self, tab: &Tab) -> bool {
        self.templates
            .accepts_shell(self.project_id(), tab.project, tab.tool)
            && self
                .templates
                .scope
                .tab()
                .is_none_or(|id| id == tab.id && self.template_session() == Some(id))
            && tab.ssh.is_none()
            && tab
                .session()
                .is_some_and(|s| !s.done() && !s.mode().contains(TermMode::ALT_SCREEN))
    }

    // Never silently fall back to the focused tab if the selected shell exits.
    fn template_shell(&self) -> Option<&Tab> {
        let layout = self.current()?;
        let target = self
            .templates
            .shell
            .or_else(|| layout.focus.filter(|&id| layout.visible(id)))?;
        self.tab(target).filter(|tab| self.compatible_shell(tab))
    }

    pub(crate) fn command_templates(&self, target: u64) -> impl Iterator<Item = (Key, &Template)> {
        let available = self.template_session() == Some(target)
            && self.tab(target).is_some_and(|tab| {
                tab.tool.is_shell()
                    && tab.ssh.is_none()
                    && tab
                        .session()
                        .is_some_and(|s| !s.mode().contains(TermMode::ALT_SCREEN))
            });
        self.templates
            .entries(&self.prefs, Some(target))
            .filter(move |(_, item)| {
                available && item.visible_to(self.project_id()) && !item.command.is_empty()
            })
    }

    pub(crate) fn insert_command_template(
        &mut self,
        target: u64,
        key: Key,
        cx: &mut Context<Self>,
    ) {
        let command = self
            .command_templates(target)
            .find(|(id, _)| *id == key)
            .map(|(_, item)| item.expand(self.project(), self.lang()));
        match command {
            Some(Ok(command)) if self.active() == Some(target) => {
                self.insert_shell_command(target, &command, cx)
            }
            Some(Err(message)) => self.show(message, cx),
            _ => self.show(self.t("目标终端已变更", "Terminal changed"), cx),
        }
    }

    fn use_template(&mut self, id: Key, target: Option<u64>, cx: &mut Context<Self>) {
        if !self.in_templates()
            || self.templates.dirty(&self.prefs)
            || self.templates.pending.is_some()
            || (target.is_some() && self.templates.picker.is_some())
            || !self.preedit.is_empty()
        {
            return;
        }
        if self.templates.id != Some(id) || !self.templates.scope.available(self.template_session())
        {
            return;
        }
        let Some(item) = self.templates.saved(&self.prefs) else {
            return;
        };
        let command = match if target.is_some() {
            item.expand(self.project(), self.lang())
        } else {
            item.preview(&self.prefs)
        } {
            Ok(command) => command,
            Err(message) => {
                self.show(message, cx);
                return;
            }
        };
        if let Some(expected) = target {
            if self.template_shell().is_none_or(|tab| tab.id != expected) {
                self.show(self.t("目标终端已变更", "Terminal changed"), cx);
                return;
            }
            self.insert_shell_command(expected, &command, cx);
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(command));
            self.show(self.t("已复制命令", "Command copied"), cx);
        }
    }

    fn insert_shell_command(&mut self, expected: u64, command: &str, cx: &mut Context<Self>) {
        let accepted = self.session(expected).is_some_and(|session| {
            let mode = session.mode();
            !mode.contains(TermMode::ALT_SCREEN) && session.input(keys::paste(command, mode))
        });
        if accepted {
            self.focus_tab(expected, cx);
            self.show(
                self.t(
                    "已填入命令，未发送回车。",
                    "Inserted without sending Enter.",
                ),
                cx,
            );
        } else {
            self.show(
                self.t(
                    "Shell 已切换或结束，未填入。",
                    "Shell changed or exited. Nothing inserted.",
                ),
                cx,
            );
        }
    }
}
