//! 只保存用户显式创建的命令模板，不读取或记录终端历史。
mod form;
mod picker;
mod quick;
pub(crate) use quick::QuickTarget;
#[cfg(test)]
mod tests;
mod view;

use crate::{
    editor::provider::code::Code,
    find::Line,
    keys,
    model::{Language, Project, Settings, Tool},
    settings::Section,
    style::*,
    workspace::{Page, Tab, Workspace},
};
use alacritty_terminal::term::TermMode;
use gpui::{
    ClipboardItem, Div, FontWeight, Keystroke, ScrollStrategy, UniformListScrollHandle, div,
    prelude::*, px, rgb,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const MAX_TAGS: usize = 8;
pub(crate) const MAX_TAG_CHARS: usize = 20;

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

pub(crate) fn parse_tags(raw: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut seen = BTreeSet::new();
    for part in raw.split(|c: char| c == ',' || c == '，' || c.is_whitespace()) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let clipped: String = trimmed.chars().take(MAX_TAG_CHARS).collect();
        let lower = clipped.to_lowercase();
        if seen.insert(lower) {
            tags.push(clipped);
            if tags.len() >= MAX_TAGS {
                break;
            }
        }
    }
    tags
}

pub(crate) fn format_tags(tags: &[String]) -> String {
    tags.join(", ")
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Template {
    pub id: u64,
    pub project: Option<u64>,
    pub name: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub use_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
}

pub(crate) fn single_line(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

pub(crate) fn multiline_command(value: &str) -> bool {
    !value.chars().any(|c| {
        (c.is_control() && !matches!(c, '\n' | '\t')) || matches!(c, '\u{2028}' | '\u{2029}')
    })
}

pub(crate) fn normalize_command(raw: &str) -> String {
    raw.replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim()
        .to_owned()
}

impl Template {
    pub fn valid(&self) -> bool {
        self.id > 0 && self.storage_valid()
    }

    fn fields_valid(&self) -> bool {
        !self.name.trim().is_empty()
            && single_line(&self.name)
            && self.name.chars().count() <= Field::Name.limit()
            && single_line(&self.category)
            && self.category.chars().count() <= Field::Category.limit()
            && self.tags.len() <= MAX_TAGS
            && self.tags.iter().all(|tag| {
                !tag.trim().is_empty()
                    && single_line(tag)
                    && tag.chars().count() <= MAX_TAG_CHARS
            })
            && single_line(&self.description)
            && self.description.chars().count() <= Field::Description.limit()
            && multiline_command(&self.command)
            && self.command.chars().count() <= Field::Command.limit()
    }

    // 兼容旧版 workspace.json 中已保存的空命令全局模板，避免升级后配置校验失败。
    fn storage_valid(&self) -> bool {
        self.fields_valid()
            && (!self.command.trim().is_empty()
                || (self.project.is_none() && self.command.is_empty()))
    }

    // 表单新建或保存时所有作用域都必须填写有效命令。
    pub(crate) fn saveable(&self) -> bool {
        self.fields_valid() && !self.command.trim().is_empty()
    }

    pub(crate) fn has_variables(&self) -> bool {
        self.command.contains("${projectPath}") || self.command.contains("${projectName}")
    }

    #[cfg(test)]
    pub(crate) fn line_count(&self) -> usize {
        if self.command.is_empty() {
            0
        } else {
            self.command.lines().count().max(1)
        }
    }

    fn visible_to(&self, project: Option<u64>) -> bool {
        self.project.is_none() || self.project == project
    }

    // Management searches all projects. Use and expansion are scope-checked separately.
    fn matches(&self, query: &str, prefs: &Settings) -> bool {
        query.is_empty()
            || [&self.name, &self.command, &self.description, &self.category]
                .iter()
                .any(|text| text.to_lowercase().contains(query))
            || self
                .tags
                .iter()
                .any(|tag| tag.to_lowercase().contains(query))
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
        // 旧版可能遗留空的全局模板，描述永远不是可复制或填入的命令。
        if self.command.trim().is_empty() {
            return Err(lang.t("尚未填写命令", "No command yet"));
        }
        if self.name.trim().is_empty() {
            return Err(lang.t("请填写模板名称", "Enter a template name"));
        }
        let invalid = lang.t(
            "命令过长或含无效控制字符",
            "Command too long or contains unsupported control characters",
        );
        if !self.saveable() {
            return Err(invalid);
        }
        // 单次扫描原始命令。变量值中的 $、空格、引号等不二次解析，也不代替用户选择 Shell 转义。
        let mut parts = self.command.split('$');
        let mut out = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            if let Some(tail) = part.strip_prefix("{projectPath}") {
                let path = project.ok_or(missing)?.path.to_str().ok_or(invalid)?;
                if !single_line(path) {
                    return Err(invalid);
                }
                out.push_str(path);
                out.push_str(tail);
            } else if let Some(tail) = part.strip_prefix("{projectName}") {
                let name = &project.ok_or(missing)?.name;
                if !single_line(name) {
                    return Err(invalid);
                }
                out.push_str(name);
                out.push_str(tail);
            } else {
                out.push('$');
                out.push_str(part);
            }
            if out.len() > 32 * 1024 {
                return Err(invalid);
            }
        }
        if !multiline_command(&out) || out.trim().is_empty() {
            return Err(invalid);
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    Search,
    Name,
    Category,
    Tags,
    Command,
    Description,
}

impl Field {
    fn limit(self) -> usize {
        match self {
            Self::Search => 128,
            Self::Name => 80,
            Self::Category => 32,
            Self::Tags => 180,
            Self::Command => 8192,
            Self::Description => 256,
        }
    }

    pub(crate) fn line_index(self) -> Option<usize> {
        match self {
            Self::Search => Some(0),
            Self::Name => Some(1),
            Self::Category => Some(2),
            Self::Tags => Some(3),
            Self::Description => Some(4),
            Self::Command => None,
        }
    }
}

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub(crate) enum CategoryTab {
    #[default]
    All,
    Frequent,
    Category(String),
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

    fn next(self) -> Self {
        match self {
            Self::All => Self::Global,
            Self::Global => Self::Project,
            Self::Project => Self::Session,
            Self::Session => Self::All,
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

pub struct Templates {
    lines: [Line; 5],
    command_code: Code,
    filter: Filter,
    category_tab: CategoryTab,
    search_cursor: Option<Key>,
    quick_cursor: Option<Key>,
    list_scroll: gpui::ScrollHandle,
    quick_scroll: gpui::ScrollHandle,
    focus: Option<Field>,
    editor_open: bool,
    show_description: bool,
    pinned: bool,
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

impl Default for Templates {
    fn default() -> Self {
        Self {
            lines: Default::default(),
            command_code: Code::plain(""),
            filter: Filter::default(),
            category_tab: CategoryTab::default(),
            search_cursor: None,
            quick_cursor: None,
            list_scroll: Default::default(),
            quick_scroll: Default::default(),
            focus: None,
            editor_open: false,
            show_description: false,
            pinned: false,
            id: None,
            scope: Scope::default(),
            local: SessionLibrary::default(),
            opened_from: None,
            shell: None,
            picker: None,
            highlighted: None,
            form_scroll: Default::default(),
            picker_scroll: UniformListScrollHandle::default(),
            pending: None,
            error: None,
        }
    }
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
        self.picker = None;
        self.pending = None;
        self.error = None;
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
        if field != Some(Field::Search) && !self.editor_open {
            self.search_cursor = None;
        }
        self.focus = field;
        self.picker = None;
        self.pending = None;
        self.error = None;
    }

    fn line(&self, field: Field) -> Option<&Line> {
        field.line_index().map(|idx| &self.lines[idx])
    }

    fn line_mut(&mut self, field: Field) -> Option<&mut Line> {
        field.line_index().map(|idx| &mut self.lines[idx])
    }

    fn value(&self, field: Field) -> &str {
        if field == Field::Command {
            self.command_code.raw()
        } else if let Some(line) = self.line(field) {
            &line.query
        } else {
            ""
        }
    }

    fn reset_results(&mut self) {
        self.search_cursor = None;
        self.quick_cursor = None;
        self.list_scroll.scroll_to_item(0);
        self.quick_scroll.scroll_to_item(0);
    }

    fn insert(&mut self, field: Field, text: &str, lang: Language) {
        if field == Field::Command {
            let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            if !multiline_command(&normalized) {
                self.error = Some(lang.t(
                    "命令包含不支持的控制字符。",
                    "Command contains unsupported control characters.",
                ));
                return;
            }
            let b = &self.command_code.buffer;
            let selection = b.selection();
            let retained = b.text[..selection.start].chars().count()
                + b.text[selection.end..].chars().count();
            if normalized.chars().count() + retained > field.limit() {
                self.error = Some(lang.t("内容过长，未插入。", "Text too long. Nothing inserted."));
                return;
            }
            self.command_code.insert(&normalized);
            if self.command_code.error {
                self.error = Some(lang.t(
                    "内容过长或含无效字符，未插入。",
                    "Text too long or invalid.",
                ));
            } else {
                self.error = None;
            }
            return;
        }
        let Some(line) = self.line_mut(field) else {
            return;
        };
        let used = line.retained(|text| text.chars().count());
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
                || self.value(Field::Category) != t.category
                || parse_tags(self.value(Field::Tags)) != t.tags
                || self.command_code.raw() != t.command
                || self.value(Field::Description) != t.description
                || self.pinned != t.pinned
        } else {
            self.scope != Scope::Global
                || self.pinned
                || !self.command_code.raw().is_empty()
                || [Field::Name, Field::Category, Field::Tags, Field::Description]
                    .into_iter()
                    .any(|f| !self.value(f).is_empty())
        }
    }

    fn clear_form(&mut self, prefs: &Settings) {
        self.id = None;
        self.scope = Scope::Global;
        self.opened_from = prefs.last;
        self.shell = None;
        self.picker = None;
        self.highlighted = None;
        self.pending = None;
        self.error = None;
        self.focus = None;
        self.editor_open = false;
        self.show_description = false;
        self.pinned = false;
        self.command_code = Code::plain("");
        self.form_scroll = Default::default();
        for field in [Field::Name, Field::Category, Field::Tags, Field::Description] {
            if let Some(line) = self.line_mut(field) {
                *line = Line::default();
            }
        }
    }

    fn select(&mut self, id: Option<Key>, prefs: &Settings) {
        self.clear_form(prefs);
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
        self.pinned = item.pinned;
        self.show_description = !item.description.trim().is_empty();
        self.command_code = Code::plain(&item.command);
        if let Some(line) = self.line_mut(Field::Name) {
            *line = Line::from_text(item.name);
        }
        if let Some(line) = self.line_mut(Field::Category) {
            *line = Line::from_text(item.category);
        }
        if let Some(line) = self.line_mut(Field::Tags) {
            *line = Line::from_text(format_tags(&item.tags));
        }
        if let Some(line) = self.line_mut(Field::Description) {
            *line = Line::from_text(item.description);
        }
    }

    fn draft(&self) -> Template {
        Template {
            id: 0,
            name: self.value(Field::Name).trim().to_owned(),
            command: normalize_command(self.command_code.raw()),
            description: self.value(Field::Description).trim().to_owned(),
            category: self.value(Field::Category).trim().to_owned(),
            pinned: self.pinned,
            tags: parse_tags(self.value(Field::Tags)),
            use_count: 0,
            last_used_at: None,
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
        if entry.command.is_empty() {
            return Err(lang.t("请填写命令内容", "Enter a command"));
        }
        if !entry.saveable() {
            return Err(lang.t(
                "命令或字段超长，或包含不支持的控制字符",
                "Fields exceed limits or contain unsupported control characters",
            ));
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
                entry.use_count = old.use_count;
                entry.last_used_at = old.last_used_at;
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
                entry.use_count = old.use_count;
                entry.last_used_at = old.last_used_at;
                *old = entry;
            }
            (None, None) => {
                entry.id = prefs.allocate();
                self.id = Some(Key::Saved(entry.id));
                prefs.templates.push(entry);
            }
            _ => return Err(missing),
        }
        if let Some(line) = self.line_mut(Field::Search) {
            *line = Line::default();
        }
        let shell = self.shell;
        self.select(self.id, prefs);
        self.shell = shell;
        if let Some(key) = self.id
            && let Some(t) = self.saved(prefs)
        {
            let reset_filter = !self.filter.includes(key, t);
            let reset_category = match &self.category_tab {
                CategoryTab::All => false,
                CategoryTab::Frequent => !t.pinned && t.use_count == 0,
                CategoryTab::Category(cat) => cat.to_lowercase() != t.category.to_lowercase(),
            };
            if reset_filter {
                self.filter = Filter::All;
            }
            if reset_category {
                self.category_tab = CategoryTab::All;
            }
        }
        Ok(())
    }

    pub(crate) fn record_use(&mut self, key: Key, prefs: &mut Settings, now: i64) -> bool {
        match key {
            Key::Saved(id) => {
                let Some(item) = prefs.templates.iter_mut().find(|t| t.id == id) else {
                    return false;
                };
                item.use_count = item.use_count.saturating_add(1);
                item.last_used_at = Some(now);
                true
            }
            Key::Session { tab, id } => {
                let Some((_, item)) = self
                    .local
                    .items
                    .iter_mut()
                    .find(|(owner, t)| *owner == tab && t.id == id)
                else {
                    return false;
                };
                item.use_count = item.use_count.saturating_add(1);
                item.last_used_at = Some(now);
                true
            }
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InsertError {
    AltScreen,
    NeedsBracketedPaste,
}

pub(super) fn insert_payload(command: &str, mode: TermMode) -> Result<Vec<u8>, InsertError> {
    if mode.contains(TermMode::ALT_SCREEN) {
        return Err(InsertError::AltScreen);
    }
    if command.contains('\n') && !mode.contains(TermMode::BRACKETED_PASTE) {
        return Err(InsertError::NeedsBracketedPaste);
    }
    Ok(keys::paste(command, mode))
}

pub(crate) fn compare_templates(a: (Key, &Template), b: (Key, &Template)) -> std::cmp::Ordering {
    let (ak, x) = a;
    let (bk, y) = b;
    y.pinned
        .cmp(&x.pinned)
        .then_with(|| (y.use_count > 0).cmp(&(x.use_count > 0)))
        .then_with(|| y.use_count.cmp(&x.use_count))
        .then_with(|| {
            y.last_used_at
                .unwrap_or(i64::MIN)
                .cmp(&x.last_used_at.unwrap_or(i64::MIN))
        })
        .then_with(|| matches!(ak, Key::Session { .. }).cmp(&matches!(bk, Key::Session { .. })))
        .then_with(|| x.name.to_lowercase().cmp(&y.name.to_lowercase()))
        .then_with(|| x.name.cmp(&y.name))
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
        let tab = &self.templates.category_tab;
        let mut items: Vec<_> = self
            .templates
            .entries(&self.prefs, self.template_session())
            .filter(|(key, item)| self.templates.filter.includes(*key, item))
            .filter(|(_, item)| match tab {
                CategoryTab::All => true,
                CategoryTab::Frequent => item.pinned || item.use_count > 0,
                CategoryTab::Category(cat) => item.category.to_lowercase() == cat.to_lowercase(),
            })
            .filter(|(key, item)| {
                item.matches(&query, &self.prefs)
                    || self
                        .template_label(*key, item)
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        items.sort_by(|&a, &b| compare_templates(a, b));
        items
    }

    fn template_categories(&self, visible_only: bool, respect_filter: bool) -> Vec<String> {
        let mut seen = BTreeMap::<String, String>::new();
        for (key, item) in self.templates.entries(&self.prefs, self.template_session()) {
            if visible_only && !item.visible_to(self.project_id()) {
                continue;
            }
            if respect_filter && !self.templates.filter.includes(key, item) {
                continue;
            }
            let cat = item.category.trim();
            if !cat.is_empty() {
                seen.entry(cat.to_lowercase())
                    .or_insert_with(|| cat.to_owned());
            }
        }
        seen.into_values().collect()
    }

    fn template_scope_total(&self, visible_only: bool) -> usize {
        self.templates
            .entries(&self.prefs, self.template_session())
            .filter(|(key, item)| {
                (!visible_only || item.visible_to(self.project_id()))
                    && self.templates.filter.includes(*key, item)
            })
            .count()
    }

    pub(super) fn record_template_use(&mut self, key: Key) {
        let now = now_unix_secs();
        if self.templates.record_use(key, &mut self.prefs, now)
            && matches!(key, Key::Saved(_))
            && self.workspace_writable()
        {
            self.save();
        }
    }

    fn template_label(&self, key: Key, item: &Template) -> String {
        if matches!(key, Key::Session { .. }) {
            return self.t("当前会话", "Session").to_owned();
        }
        item.project
            .and_then(|id| self.prefs.project(id))
            .map(|project| format!("{}: {}", self.t("项目", "Project"), project.name))
            .unwrap_or_else(|| self.t("全局", "Global").into())
    }

    fn in_templates(&self) -> bool {
        self.page == Page::Settings && self.section == Section::Templates
    }

    pub(crate) fn template_editor_visible(&self) -> bool {
        (self.in_templates() || self.quick_target().is_some()) && self.templates.editor_open
    }

    pub(crate) fn template_command_mut(&mut self, activate: bool) -> Option<&mut Code> {
        if !self.template_editor_visible() || self.templates.pending.is_some() {
            return None;
        }
        if activate {
            self.templates.focus(Some(Field::Command));
        }
        (self.templates.focus == Some(Field::Command)).then_some(&mut self.templates.command_code)
    }

    pub(crate) fn template_command(&self) -> Option<&Code> {
        self.template_editor_visible()
            .then_some(&self.templates.command_code)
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

    pub(super) fn open_template_editor(&mut self, id: Option<Key>, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.templates.select(id, &self.prefs);
        self.templates.editor_open = true;
        self.templates.focus(Some(Field::Name));
        cx.notify();
    }

    pub(super) fn close_template_editor_immediate(&mut self, cx: &mut Context<Self>) {
        self.preedit.clear();
        self.templates.clear_form(&self.prefs);
        if self.quick_target().is_some() {
            self.templates.focus(Some(Field::Search));
        }
        cx.notify();
    }

    pub(super) fn request_close_template_editor(&mut self, cx: &mut Context<Self>) {
        if !self.templates.editor_open {
            return;
        }
        self.preedit.clear();
        self.templates.picker = None;
        if self.templates.dirty(&self.prefs) {
            self.templates.pending = Some(Pending::Discard(None));
            cx.notify();
        } else {
            self.close_template_editor_immediate(cx);
        }
    }

    pub(super) fn insert_template_variable(&mut self, token: &str, cx: &mut Context<Self>) {
        if !self.template_editor_visible() || self.templates.pending.is_some() {
            return;
        }
        self.preedit.clear();
        self.templates.focus(Some(Field::Command));
        self.templates.insert(Field::Command, token, self.lang());
        cx.notify();
    }

    pub(super) fn toggle_template_pin(&mut self, key: Key, cx: &mut Context<Self>) {
        match key {
            Key::Session { tab, id } => {
                if self.template_session() != Some(tab) {
                    return;
                }
                if let Some((_, item)) = self
                    .templates
                    .local
                    .items
                    .iter_mut()
                    .find(|(owner, t)| *owner == tab && t.id == id)
                {
                    item.pinned = !item.pinned;
                    let pinned = item.pinned;
                    if self.templates.id == Some(key) {
                        self.templates.pinned = pinned;
                    }
                    self.show(
                        if pinned {
                            self.t("已置顶模板", "Template pinned")
                        } else {
                            self.t("已取消置顶", "Template unpinned")
                        },
                        cx,
                    );
                }
            }
            Key::Saved(id) => {
                if !self.provider_writable(cx) {
                    return;
                }
                let Some(item) = self.prefs.templates.iter_mut().find(|t| t.id == id) else {
                    return;
                };
                item.pinned = !item.pinned;
                let pinned = item.pinned;
                if self.templates.id == Some(key) {
                    self.templates.pinned = pinned;
                }
                let msg = if pinned {
                    self.t("已置顶模板", "Template pinned")
                } else {
                    self.t("已取消置顶", "Template unpinned")
                };
                self.save_provider_change(msg.into(), cx);
            }
        }
        cx.notify();
    }

    pub(super) fn copy_template_by_key(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(item) = self
            .templates
            .entries(&self.prefs, self.template_session())
            .find(|(id, _)| *id == key)
            .map(|(_, t)| t)
        else {
            return;
        };
        let result = if self.quick_target().is_some() {
            item.expand(self.project(), self.lang())
        } else {
            item.preview(&self.prefs)
        };
        match result {
            Ok(command) => {
                cx.write_to_clipboard(ClipboardItem::new_string(command));
                self.show(self.t("已复制命令", "Command copied"), cx);
            }
            Err(message) => self.show(message, cx),
        }
    }

    pub(super) fn insert_template_by_key(
        &mut self,
        key: Key,
        target: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let Some(expected) = target else {
            self.show(
                self.t("请先在当前项目启动普通 Shell", "Start a local shell in this project first"),
                cx,
            );
            return;
        };
        let Some(item) = self
            .templates
            .entries(&self.prefs, self.template_session())
            .find(|(id, _)| *id == key)
            .map(|(_, t)| t)
        else {
            return;
        };
        let command = match item.expand(self.project(), self.lang()) {
            Ok(command) => command,
            Err(message) => {
                self.show(message, cx);
                return;
            }
        };
        if self.template_shell().is_none_or(|tab| tab.id != expected) {
            self.show(self.t("目标终端已变更", "Terminal changed"), cx);
            return;
        }
        if self.insert_shell_command(expected, &command, cx) {
            self.record_template_use(key);
        }
    }

    pub(super) fn delete_template_by_key(&mut self, key: Key, cx: &mut Context<Self>) {
        let local = matches!(key, Key::Session { .. });
        if !local && !self.provider_writable(cx) {
            return;
        }
        if !self.templates.editor_open {
            self.templates.select(Some(key), &self.prefs);
        }
        if self.templates.delete(key, &mut self.prefs) {
            self.templates.clear_form(&self.prefs);
            if self.templates.search_cursor == Some(key) {
                self.templates.search_cursor = None;
            }
            if self.templates.quick_cursor == Some(key) {
                self.templates.quick_cursor = None;
            }
            if self.quick_target().is_some() {
                self.templates.focus(Some(Field::Search));
            }
            if local {
                self.show(self.t("会话模板已删除", "Session template deleted"), cx);
            } else {
                self.save_provider_change(self.t("模板已删除", "Template deleted").into(), cx);
            }
        }
        cx.notify();
    }

    fn confirm_template(&mut self, cx: &mut Context<Self>) {
        match self.templates.pending.take() {
            Some(Pending::Delete(id)) => self.delete_template_by_key(id, cx),
            Some(Pending::Discard(next)) => {
                if let Some(next_id) = next {
                    self.open_template_editor(Some(next_id), cx);
                } else {
                    self.close_template_editor_immediate(cx);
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
        let active = self.template_session();
        match self.templates.save_to(&mut self.prefs, active) {
            Ok(()) => {
                let saved_id = self.templates.id;
                self.templates.clear_form(&self.prefs);
                if self.quick_target().is_some() {
                    self.templates.quick_cursor = saved_id;
                    self.templates.focus(Some(Field::Search));
                    if let Some(index) = self
                        .quick_items()
                        .iter()
                        .position(|(key, _)| Some(*key) == saved_id)
                    {
                        self.templates.quick_scroll.scroll_to_item(index);
                    }
                } else {
                    self.templates.search_cursor = saved_id;
                    if let Some(index) = self
                        .matching_templates()
                        .iter()
                        .position(|(key, _)| Some(*key) == saved_id)
                    {
                        self.templates.list_scroll.scroll_to_item(index);
                    }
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
            }
            Err(error) => self.templates.error = Some(error),
        }
        cx.notify();
    }

    pub(super) fn template_editor_key(
        &mut self,
        key: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let ctrl = key.modifiers.control && !key.modifiers.shift && !key.modifiers.alt;
        let name = key.key.as_str();
        match name {
            "escape" if self.templates.pending.is_some() || self.templates.picker.is_some() => {
                self.templates.picker = None;
                self.templates.pending = None;
                self.templates.error = None;
            }
            "escape" => self.request_close_template_editor(cx),
            _ if self.templates.pending.is_some() => return true,
            _ if let Some(picker) = self.templates.picker => {
                self.template_picker_key(picker, name);
            }
            "f4" if matches!(self.templates.scope, Scope::Project(_))
                && self.templates.id.is_none() =>
            {
                self.open_template_picker(Picker::Project);
            }
            "s" if ctrl => self.save_template(cx),
            "enter" if ctrl => self.save_template(cx),
            "tab" => {
                let mut fields = vec![Field::Name, Field::Category, Field::Tags, Field::Command];
                if self.templates.show_description
                    || !self.templates.value(Field::Description).is_empty()
                {
                    fields.push(Field::Description);
                }
                let idx = self
                    .templates
                    .focus
                    .and_then(|f| fields.iter().position(|&x| x == f));
                let next = match (idx, key.modifiers.shift) {
                    (None, _) => 0,
                    (Some(i), false) => (i + 1) % fields.len(),
                    (Some(i), true) => (i + fields.len() - 1) % fields.len(),
                };
                self.templates.focus(Some(fields[next]));
            }
            _ => match self.templates.focus {
                Some(Field::Command) => {
                    if name == "v" && ctrl {
                        if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                            self.template_insert(&value);
                        }
                        cx.notify();
                        return true;
                    }
                    if name == "enter"
                        && !key.modifiers.control
                        && self.templates.command_code.raw().chars().count()
                            >= Field::Command.limit()
                    {
                        self.templates.error =
                            Some(self.t("内容过长，未插入。", "Text too long. Nothing inserted."));
                        cx.notify();
                        return true;
                    }
                    if self.templates.command_code.key(key, cx) {
                        self.templates.error = None;
                        cx.notify();
                        return true;
                    }
                    return key.modifiers.control || key.modifiers.alt;
                }
                Some(field) if field != Field::Search => {
                    let Some(line) = self.templates.line_mut(field) else {
                        return false;
                    };
                    match name {
                        "enter" => {
                            if self.templates.draft().saveable() {
                                self.save_template(cx);
                            } else {
                                let next = match field {
                                    Field::Name => Field::Category,
                                    Field::Category => Field::Tags,
                                    Field::Tags => Field::Command,
                                    _ => Field::Command,
                                };
                                self.templates.focus(Some(next));
                            }
                        }
                        "a" if ctrl => line.select_all(),
                        "c" if ctrl && line.selected() => {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                line.selected_text().to_owned(),
                            ));
                        }
                        "v" if ctrl => {
                            if let Some(value) =
                                cx.read_from_clipboard().and_then(|item| item.text())
                            {
                                self.template_insert(&value);
                            }
                        }
                        "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                            line.edit(name);
                            self.templates.error = None;
                        }
                        _ => return key.modifiers.control || key.modifiers.alt,
                    }
                }
                _ => return key.modifiers.control || key.modifiers.alt,
            },
        }
        cx.notify();
        true
    }

    pub fn template_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.in_templates() {
            return false;
        }
        if self.templates.editor_open {
            return self.template_editor_key(key, cx);
        }
        let ctrl = key.modifiers.control && !key.modifiers.shift && !key.modifiers.alt;
        let name = key.key.as_str();
        let field = self.templates.focus;
        match name {
            "escape" if self.templates.pending.is_some() || self.templates.picker.is_some() => {
                self.templates.picker = None;
                self.templates.pending = None;
                self.templates.error = None;
            }
            _ if self.templates.pending.is_some() => return true,
            _ if let Some(picker) = self.templates.picker => {
                self.template_picker_key(picker, name);
            }
            "f4" if self.here().filter(|tab| self.compatible_shell(tab)).count() >= 2 => {
                self.open_template_picker(Picker::Shell);
            }
            "escape" if field == Some(Field::Search) => {
                if !self.templates.value(Field::Search).is_empty() {
                    if let Some(line) = self.templates.line_mut(Field::Search) {
                        *line = Line::default();
                    }
                    self.templates.reset_results();
                } else {
                    self.templates.focus(None);
                }
            }
            "n" if ctrl => self.open_template_editor(None, cx),
            "f" if ctrl => {
                self.templates.focus(Some(Field::Search));
                if let Some(line) = self.templates.line_mut(Field::Search) {
                    line.select_all();
                }
            }
            "up" | "down" | "enter"
                if field == Some(Field::Search)
                    || (field.is_none()
                        && (name != "enter" || self.templates.search_cursor.is_some())) =>
            {
                let items = self.matching_templates();
                if items.is_empty() {
                    return field == Some(Field::Search);
                }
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
                        self.open_template_editor(Some(key), cx);
                    } else {
                        self.templates.search_cursor = Some(key);
                        self.templates.list_scroll.scroll_to_item(next);
                    }
                }
            }
            "c" if ctrl => {
                if field == Some(Field::Search)
                    && self
                        .templates
                        .line(Field::Search)
                        .is_some_and(Line::selected)
                {
                    if let Some(line) = self.templates.line(Field::Search) {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            line.selected_text().to_owned(),
                        ));
                    }
                } else if let Some(key) = self.templates.search_cursor {
                    self.copy_template_by_key(key, cx);
                } else {
                    return false;
                }
            }
            _ => {
                if field != Some(Field::Search) {
                    return false;
                }
                let Some(line) = self.templates.line_mut(Field::Search) else {
                    return false;
                };
                match name {
                    "a" if ctrl => line.select_all(),
                    "v" if ctrl => {
                        if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                            self.template_insert(&value);
                        }
                    }
                    "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                        line.edit(name);
                        if matches!(name, "backspace" | "delete") {
                            self.templates.reset_results();
                        }
                        self.templates.error = None;
                    }
                    _ => return key.modifiers.control || key.modifiers.alt,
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
            && tab.session().is_some_and(|s| {
                !s.is_plugin() && !s.done() && !s.mode().contains(TermMode::ALT_SCREEN)
            })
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
                    && tab
                        .session()
                        .is_some_and(|s| !s.is_plugin() && !s.mode().contains(TermMode::ALT_SCREEN))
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
                if self.insert_shell_command(target, &command, cx) {
                    self.record_template_use(key);
                }
            }
            Some(Err(message)) => self.show(message, cx),
            _ => self.show(self.t("目标终端已变更", "Terminal changed"), cx),
        }
    }

    fn insert_shell_command(
        &mut self,
        expected: u64,
        command: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.session(expected) else {
            self.show(
                self.t(
                    "Shell 已切换或结束，未填入。",
                    "Shell changed or exited. Nothing inserted.",
                ),
                cx,
            );
            return false;
        };
        let bytes = match insert_payload(command, session.mode()) {
            Ok(bytes) => bytes,
            Err(InsertError::AltScreen) => {
                self.show(
                    self.t(
                        "备用屏幕不支持填入命令。",
                        "Cannot insert commands on an alternate screen.",
                    ),
                    cx,
                );
                return false;
            }
            Err(InsertError::NeedsBracketedPaste) => {
                self.show(
                    self.t(
                        "当前 Shell 不支持多行仅填入，请复制或直接执行",
                        "This shell cannot insert multi-line text without running. Copy or run it instead.",
                    ),
                    cx,
                );
                return false;
            }
        };
        if session.input(bytes) {
            self.focus_tab(expected, cx);
            self.show(
                self.t(
                    "已填入命令，未发送回车。",
                    "Inserted without sending Enter.",
                ),
                cx,
            );
            true
        } else {
            self.show(
                self.t(
                    "Shell 已切换或结束，未填入。",
                    "Shell changed or exited. Nothing inserted.",
                ),
                cx,
            );
            false
        }
    }
}
