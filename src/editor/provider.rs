//! 托管供应商的草稿。已经保存的密钥不进入表单，也不展示或复制本次输入。
pub(crate) mod code;
mod wrap;
use code::Code;
mod roles;
mod view;
use super::{Draft, Editor, Line, Tool, Workspace};
use crate::{
    find::{Caret, Input},
    model::{Language, Provider},
    provider::{self, ClaudeRole, KeyChange, Managed, strip_one_m},
};
use gpui::{
    ClipboardItem, Context, Keystroke, ScrollStrategy, UniformListScrollHandle, prelude::*,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Side {
    Source,
    Target,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum RolePart {
    Label,
    Request,
}

// 字段顺序即 Tab 顺序。使用单调分配的行 ID，删除一行不会改变其他行的身份。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Field {
    Name,
    Url,
    Model,
    Website,
    Category,
    Key,
    Role(ClaudeRole, RolePart),
    Mapping(usize, Side),
    UserAgent,
    Headers,
    Body,
    Document,
    Notes,
    Common,
}

impl Field {
    fn multiline(self) -> bool {
        matches!(
            self,
            Self::Headers | Self::Body | Self::Common | Self::Document | Self::Notes
        )
    }
    fn limit(self) -> usize {
        match self {
            Self::Name | Self::Category => 128,
            Self::Url | Self::Website => 2048,
            Self::Model | Self::Role(..) | Self::Mapping(..) | Self::UserAgent => 512,
            Self::Key => 8192,
            Self::Notes => 4096,
            Self::Headers | Self::Body | Self::Document | Self::Common => 65536,
        }
    }
    fn model_choice(self) -> bool {
        matches!(
            self,
            Self::Model | Self::Role(_, RolePart::Request) | Self::Mapping(_, Side::Target)
        )
    }
}

#[derive(Default)]
pub(crate) struct KeyInput {
    pub(crate) value: Zeroizing<String>,
    caret: Caret,
}

impl KeyInput {
    pub(crate) fn select_all(&mut self) {
        self.caret.select_all(self.value.len());
    }

    pub(crate) fn press(&mut self, position: gpui::Point<gpui::Pixels>) {
        self.caret.press(position);
    }

    pub(crate) fn input<'a>(&'a self, hint: &'a str, active: bool) -> Input<'a> {
        Input {
            text: &self.value,
            caret: &self.caret,
            hint,
            // 密钥只接受可见 ASCII，组字内容不参与显示。
            preedit: "",
            mask: true,
            active,
            bubble: false,
            size: 14.,
        }
    }

    fn remove_selection(&mut self) -> bool {
        let range = self.caret.selection(self.value.len());
        self.caret.place(range.start);
        self.value.drain(range.clone());
        !range.is_empty()
    }

    pub(crate) fn insert(&mut self, input: &str) -> bool {
        let input = input.trim();
        let len = self.value.len();
        let used = len - self.caret.selection(len).len();
        if input.is_empty()
            || !input.bytes().all(|b| b.is_ascii_graphic())
            || used + input.len() > Field::Key.limit()
        {
            return false;
        }
        self.remove_selection();
        if self.value.is_empty() {
            self.value.reserve_exact(Field::Key.limit());
        }
        let at = self.caret.at(self.value.len());
        self.value.insert_str(at, input);
        self.caret.place(at + input.len());
        true
    }

    pub(crate) fn edit(&mut self, key: &str) -> bool {
        if matches!(key, "backspace" | "delete") && self.remove_selection() {
            return true;
        }
        let len = self.value.len();
        let range = self.caret.selection(len);
        let at = self.caret.at(len);
        let at = match key {
            "left" if !range.is_empty() => range.start,
            "right" if !range.is_empty() => range.end,
            "left" => at.saturating_sub(1),
            "right" => (at + 1).min(len),
            "home" => 0,
            "end" => len,
            "backspace" if at > 0 => {
                self.value.remove(at - 1);
                self.caret.place(at - 1);
                return true;
            }
            "delete" if at < len => {
                self.value.remove(at);
                return true;
            }
            _ => return false,
        };
        self.caret.place(at);
        false
    }
}

pub(super) struct Form {
    id: Option<u64>,
    tool: Tool,
    lang: Language,
    original_url: String,
    allow_http: bool,
    selected_key: Option<u64>,
    key_menu: bool,
    auth_menu: bool,
    token: bool,
    full_url: bool,
    key_count: usize,
    remove_key: bool,
    codes: BTreeMap<Field, Code>,
    auth_document: String,
    fields: BTreeMap<Field, Line>,
    next_mapping: usize,
    key: KeyInput,
    active: Field,
    use_common: bool,
    models: Vec<String>,
    menu: UniformListScrollHandle,
    fetching: Option<Arc<()>>,
    showing: bool,
    highlighted: usize,
    roles_open: bool,
    previewing: bool,
    one_m: BTreeSet<Field>,
    local_models: Vec<(String, &'static str)>,
    remote: Vec<String>,
}

impl Form {
    fn new(
        id: Option<u64>,
        tool: Tool,
        name: &str,
        source: &Managed,
        common: &str,
        lang: Language,
    ) -> Self {
        use Field::*;
        let mut codes = BTreeMap::new();
        let mut fields: BTreeMap<_, _> = [
            (Name, name),
            (Url, &source.base_url),
            (Model, &source.model),
            (Website, &source.website),
            (Category, &source.category),
            (Key, ""),
            (UserAgent, &source.user_agent),
            (Headers, &source.headers),
            (
                Body,
                if source.body.is_empty() {
                    "{}"
                } else {
                    &source.body
                },
            ),
            (Document, &source.document),
            (Common, common),
            (Notes, &source.notes),
        ]
        .into_iter()
        .map(|(field, raw)| {
            if field.multiline() {
                let mut code = Code::new(raw);
                code.buffer.notes = field == Notes;
                code.touched = !raw.trim().is_empty();
                codes.insert(field, code);
                (field, Line::default())
            } else {
                (field, Line::from_text(raw.into()))
            }
        })
        .collect();
        // 入库和载入时已验证为字符串映射，空字符串也是允许的空配置。
        let mapping =
            serde_json::from_str::<BTreeMap<String, String>>(&source.mapping).unwrap_or_default();
        let next_mapping = mapping.len();
        for (row, (source, target)) in mapping.into_iter().enumerate() {
            fields.insert(Mapping(row, Side::Source), Line::from_text(source));
            fields.insert(Mapping(row, Side::Target), Line::from_text(target));
        }
        let mut form = Self {
            next_mapping,
            codes,
            auth_document: source.auth_document.clone(),
            id,
            tool,
            lang,
            fields,
            original_url: source.base_url.clone(),
            allow_http: source.allow_http,
            selected_key: source.active_key().map(|k| k.id),
            key_menu: false,
            auth_menu: false,
            token: source.claude_token || (id.is_none() && tool == Tool::Claude),
            full_url: source.full_url,
            key_count: source.keys.len(),
            remove_key: false,
            key: KeyInput::default(),
            active: Name,
            use_common: source.use_common,
            models: Vec::new(),
            menu: UniformListScrollHandle::new(),
            fetching: None,
            showing: false,
            highlighted: 0,
            roles_open: false,
            previewing: false,
            one_m: BTreeSet::new(),
            local_models: Vec::new(),
            remote: Vec::new(),
        };
        if tool == Tool::Claude {
            form.load_roles(source);
        }
        form.generate();
        form
    }
    fn generate(&mut self) {
        if self.codes[&Field::Document].touched {
            return;
        }
        let mut data = Managed::new(self.tool);
        data.model = self.request_value(Field::Model);
        data.base_url = self.value(Field::Url);
        data.use_common = self.use_common;
        if self.tool == Tool::Claude {
            self.store_roles(&mut data);
        }
        let raw = data.template(self.tool, self.get(Field::Common));
        self.codes.insert(Field::Document, Code::new(&raw));
    }
    fn get(&self, field: Field) -> &str {
        if let Some(code) = self.codes.get(&field) {
            return code.raw();
        }
        &self.fields[&field].query
    }
    fn value(&self, field: Field) -> String {
        if field.multiline() {
            self.get(field).into()
        } else {
            self.get(field).trim().to_owned()
        }
    }
    fn mapping_ids(&self) -> impl Iterator<Item = usize> + '_ {
        self.fields.keys().filter_map(|field| match field {
            Field::Mapping(id, Side::Source) => Some(*id),
            _ => None,
        })
    }

    fn add_mapping(&mut self) {
        let id = self.next_mapping;
        self.next_mapping += 1;
        for side in [Side::Source, Side::Target] {
            self.fields
                .insert(Field::Mapping(id, side), Line::default());
        }
        self.active = Field::Mapping(id, Side::Source);
        self.showing = false;
    }

    fn remove_mapping(&mut self, id: usize) {
        for side in [Side::Source, Side::Target] {
            self.fields.remove(&Field::Mapping(id, side));
        }
        if !self.fields.contains_key(&self.active) {
            self.active = Field::Model;
        }
        self.showing = false;
    }

    fn active_row(&self) -> usize {
        let advanced = 3
            + usize::from(self.tool == Tool::Claude)
            + if self.roles_open {
                1 + ClaudeRole::ALL.len()
            } else {
                0
            };
        let first = advanced + 4;
        let row = match self.active {
            Field::Name => 0,
            Field::Url | Field::Model => 1,
            Field::Key => 4,
            Field::Website | Field::Category => 2,
            Field::Notes => first + self.mapping_ids().count() + 3,
            Field::Role(role, _) => 8 + role as usize,
            Field::Mapping(id, _) => first + self.mapping_ids().take_while(|&n| n < id).count(),
            Field::UserAgent => first + self.mapping_ids().count(),
            Field::Headers | Field::Body => first + self.mapping_ids().count() + 1,
            Field::Document | Field::Common => first + self.mapping_ids().count() + 2,
        };
        row + usize::from(row > 1 && self.http_warning())
    }

    fn visible(&self, field: Field) -> bool {
        match field {
            Field::Role(..) => self.roles_open,
            Field::Common => false,
            _ => true,
        }
    }

    fn next_field(&mut self, back: bool) {
        self.auth_menu = false;
        self.key_menu = false;
        let order: Vec<_> = self
            .fields
            .keys()
            .copied()
            .filter(|&field| self.visible(field))
            .collect();
        let index = order
            .iter()
            .position(|field| *field == self.active)
            .unwrap_or_default();
        let step = if back { order.len() - 1 } else { 1 };
        self.active = order[(index + step) % order.len()];
        self.showing = false;
    }

    fn model_target(&self) -> Field {
        match self.active {
            Field::Mapping(id, _) => Field::Mapping(id, Side::Target),
            Field::Role(role, _) => Field::Role(role, RolePart::Request),
            _ => Field::Model,
        }
    }

    fn managed(&self) -> Result<Managed, &'static str> {
        let mut data = Managed::new(self.tool);
        data.base_url = self.value(Field::Url);
        data.allow_http = self.allow_http && self.http_warning();
        data.model = self.request_value(Field::Model);
        if self.tool == Tool::Claude {
            self.store_roles(&mut data);
        }
        data.claude_token = self.token;
        data.full_url = self.full_url;
        data.website = self.value(Field::Website);
        data.category = self.value(Field::Category);
        let mut mapping = BTreeMap::new();
        for row in self.mapping_ids() {
            let from = self.get(Field::Mapping(row, Side::Source)).trim();
            let to = self.get(Field::Mapping(row, Side::Target)).trim();
            if from.is_empty() || to.is_empty() {
                return Err(self.lang.t(
                    "请填全源模型和实际模型，或删除空行。",
                    "Fill in both model names or remove the empty row.",
                ));
            }
            if mapping.insert(from, to).is_some() {
                return Err(self
                    .lang
                    .t("源模型不能重复。", "Source model names must be unique."));
            }
        }
        data.mapping = serde_json::to_string(&mapping)
            .map_err(|_| self.lang.t("模型映射无效", "Invalid model mapping"))?;
        data.user_agent = self.value(Field::UserAgent);
        data.auth_document = self.auth_document.clone();
        data.body = self.value(Field::Body);
        if self.codes.values().any(|c| c.error) {
            return Err(self
                .lang
                .t("请先修正未插入的内容", "Resolve rejected input first"));
        }
        data.headers = self.value(Field::Headers);
        data.document = self.value(Field::Document);
        data.use_common = self.use_common;
        data.notes = self.value(Field::Notes);
        data.validate_source(self.lang).map_err(|_| {
            self.lang.t(
                "疑似凭据，请检查配置与注释。",
                "Remove credentials from settings and comments.",
            )
        })?;
        Ok(data)
    }
    fn key_change(&self) -> KeyChange<'_> {
        if self.remove_key {
            KeyChange::Remove
        } else if self.key.value.is_empty() {
            KeyChange::Keep
        } else if let Some(id) = self.selected_key {
            KeyChange::Selected(id, &self.key.value)
        } else {
            KeyChange::Replace(&self.key.value)
        }
    }
    fn changed(&mut self) {
        if matches!(self.active, Field::Url | Field::Model | Field::Role(..)) {
            self.generate();
        }
        if self.showing && self.active.model_choice() {
            self.refresh_choices(true);
        } else {
            self.showing = false;
        }
        if self.active == Field::Url {
            self.key = KeyInput::default();
            self.allow_http = false;
        }
        if matches!(self.active, Field::Url | Field::Key) {
            self.replace_models(Vec::new());
            self.fetching = None;
        }
    }
    pub(super) fn insert(&mut self, text: &str) -> Result<(), &'static str> {
        if self.previewing {
            return Ok(());
        }
        let old = self.role_value();
        if self.active == Field::Key {
            if !self.key.insert(text) {
                return Err(self.lang.t(
                    "密钥为空、含空格或格式无效。",
                    "Empty or invalid key. Use printable characters without spaces.",
                ));
            }
            self.remove_key = false;
        } else {
            if let Some(code) = self.codes.get_mut(&self.active) {
                code.insert(text);
                return Ok(());
            }
            let input = text.to_owned();
            let line = self
                .fields
                .get_mut(&self.active)
                .expect("active provider field");
            let used = line.retained(|text| text.chars().count());
            if input.chars().any(char::is_control)
                || used + input.chars().count() > self.active.limit()
            {
                return Err(self.lang.t(
                    "内容过长或含无效控制字符，未插入。",
                    "Too long or contains invalid control characters. Nothing inserted.",
                ));
            }
            line.insert(&input, self.active.limit());
        }
        self.sync_role(old);
        self.changed();
        Ok(())
    }
    fn edit(&mut self, key: &str) {
        let previous = self.role_value();
        let changed = if self.active == Field::Key {
            self.key.edit(key)
        } else {
            let line = self
                .fields
                .get_mut(&self.active)
                .expect("active provider field");
            let old = line.query.len();
            line.edit(key);
            old != line.query.len()
        };
        if changed {
            self.sync_role(previous);
            self.changed();
        }
    }
    fn needs_new_key(&self) -> bool {
        self.key_count != 0
            && !self.remove_key
            && self.get(Field::Url).trim() != self.original_url.trim()
            && self.key.value.is_empty()
    }
    fn http_warning(&self) -> bool {
        provider::platform::needs_http_consent(self.get(Field::Url).trim())
    }
    fn can_fetch(&self) -> bool {
        !self.get(Field::Url).trim().is_empty()
            && (self.allow_http || !self.http_warning())
            && !self.needs_new_key()
            && !self.remove_key
            && (self.key_count != 0 || !self.key.value.is_empty())
            && self.fetching.is_none()
    }
    fn select(&mut self, index: usize) {
        if let Some(model) = self.models.get(index).cloned() {
            self.active = self.model_target();
            let old = self.role_value();
            self.fields.insert(self.active, Line::from_text(model));
            self.sync_role(old);
            self.showing = false;
            self.highlighted = index;
            self.generate();
        }
    }
}

impl Workspace {
    pub fn edit_provider(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        let mut form = if let Some(id) = id {
            let Some(provider) = self.prefs.providers.iter().find(|p| p.id == id) else {
                return;
            };
            let Some(source) = provider.managed.as_ref() else {
                self.edit_reference(Some(id), cx);
                return;
            };
            Form::new(
                Some(id),
                provider.tool,
                &provider.name,
                source,
                self.prefs.common(provider.tool),
                self.lang(),
            )
        } else {
            let tool = self.provider_tool;
            Form::new(
                None,
                tool,
                "",
                &Managed::new(tool),
                self.prefs.common(tool),
                self.lang(),
            )
        };
        form.suggest(&self.prefs);
        let detail = self.catalog.take_detail();
        self.show_editor(
            Editor::new(Draft::Managed(Box::new(form)), String::new(), None, None),
            cx,
        );
        self.catalog.restore_detail(detail);
    }

    fn cancel_provider_form(&mut self, cx: &mut Context<Self>) {
        self.resume_preview(cx);
        self.editor = None;
        self.preedit.clear();
        self.cursor = None;
    }
    pub(super) fn save_managed_form(
        &mut self,
        form: &Form,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if form.get(Field::Name).trim().is_empty() {
            return Err(self
                .t("请填写供应商名称。", "A provider name is required.")
                .into());
        }
        if form.needs_new_key() {
            return Err(self
                .t(
                    "请求 URL 已修改，请重新输入密钥。",
                    "Endpoint changed. Enter a new API key.",
                )
                .into());
        }
        self.store_managed(
            Provider {
                id: form.id.unwrap_or(0),
                tool: form.tool,
                name: form.value(Field::Name),
                managed: Some(form.managed()?),
                target: String::new(),
            },
            form.value(Field::Common),
            form.key_change(),
            cx,
        )?;
        self.resume_preview(cx);
        Ok(())
    }

    fn fetch_provider_models(&mut self, cx: &mut Context<Self>) {
        if !self.preedit.is_empty() {
            return;
        }
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Draft::Managed(form) = &mut editor.draft else {
            return;
        };
        if !form.can_fetch() {
            return;
        }
        let url = form.value(Field::Url);
        let tool = form.tool;
        let origin = form.active;
        let key = form.key.value.clone();
        let mut original = if key.is_empty() {
            form.id
                .and_then(|id| {
                    self.prefs
                        .providers
                        .iter()
                        .find(|p| p.id == id && p.tool == tool)?
                        .managed
                        .as_ref()
                })
                .filter(|m| m.base_url.trim() == url)
                .cloned()
        } else {
            None
        };
        if let (Some(m), Some(selected)) = (&mut original, form.selected_key) {
            for entry in &mut m.keys {
                entry.active = entry.id == selected;
            }
        }
        let request = Arc::new(());
        form.fetching = Some(request.clone());
        form.replace_models(Vec::new());
        form.showing = false;
        editor.error = None;
        cx.notify();
        let token = form.token;
        let full_url = form.full_url;
        let allow_http = form.allow_http;
        let task = cx.background_spawn(async move {
            provider::fetch_models(
                tool,
                &url,
                &key,
                original.as_ref(),
                token,
                full_url,
                allow_http,
            )
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                let Some(editor) = &mut ui.editor else {
                    return;
                };
                let Draft::Managed(form) = &mut editor.draft else {
                    return;
                };
                if !form
                    .fetching
                    .as_ref()
                    .is_some_and(|token| Arc::ptr_eq(token, &request))
                {
                    return;
                }
                form.fetching = None;
                match result {
                    Err(msg) => editor.error = Some(msg),
                    Ok(items) if items.is_empty() => {
                        editor.error = Some(
                            form.lang
                                .t("接口未返回可选模型。", "The endpoint returned no models.")
                                .into(),
                        )
                    }
                    Ok(items) => {
                        form.replace_models(items);
                        form.highlighted = 0;
                        if form.active == origin && !form.previewing && ui.preedit.is_empty() {
                            form.active = form.model_target();
                            form.refresh_choices(true);
                            form.showing = !form.models.is_empty();
                            editor.form_scroll.scroll_to_item(form.active_row());
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn managed_editor_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let Draft::Managed(form) = &mut editor.draft else {
            return;
        };
        let name = key.key.as_str();
        let ctrl = key.modifiers.control;
        if form.previewing {
            if name == "escape" {
                form.previewing = false;
                self.preedit.clear();
                cx.notify();
            } else if ctrl && name == "s" {
                self.submit_editor(cx);
            }
            return;
        }
        if let Some(code) = form.codes.get_mut(&form.active)
            && code.key(key, cx)
        {
            editor.error = None;
            return;
        }
        let len = form.models.len();
        match name {
            "escape" if form.auth_menu => form.auth_menu = false,
            "escape" if form.key_menu => form.key_menu = false,
            "escape" if form.showing => form.showing = false,
            "escape" => self.cancel_provider_form(cx),
            "up" | "down" if form.showing && len > 0 => {
                form.highlighted =
                    (form.highlighted + if name == "up" { len - 1 } else { 1 }) % len;
                form.menu
                    .scroll_to_item(form.highlighted, ScrollStrategy::Nearest);
            }
            "f4" | "down" if name == "f4" || key.modifiers.alt || form.active.model_choice() => {
                form.showing = !form.showing;
                form.active = form.model_target();
                if form.showing {
                    form.refresh_choices(true);
                    form.showing = !form.models.is_empty();
                }
                editor.form_scroll.scroll_to_item(form.active_row());
            }
            "enter" if form.showing => form.select(form.highlighted),
            "tab" => {
                form.next_field(key.modifiers.shift);
                editor.form_scroll.scroll_to_item(form.active_row());
            }
            "a" if ctrl => {
                if form.active == Field::Key {
                    form.key.select_all();
                } else if let Some(line) = form.fields.get_mut(&form.active) {
                    line.select_all();
                }
            }
            "c" if ctrl => {
                if form.active != Field::Key && form.fields[&form.active].selected() {
                    let line = &form.fields[&form.active];
                    // 完整选中时连同模型后缀一起复制，局部选区只复制所见文字。
                    let copied = if line.retained(str::len) == 0 {
                        form.value(form.active)
                    } else {
                        line.selected_text().to_owned()
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(copied));
                }
            }
            "v" if ctrl => self.paste(cx),
            "s" if ctrl => self.submit_editor(cx),
            "enter" => self.submit_editor(cx),
            "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                form.edit(name);
                editor.error = None;
            }
            _ => return,
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Form {
        let mut source = Managed::new(Tool::Codex);
        source.base_url = "https://one.example.invalid/v1".to_owned();
        source
            .keys
            .push(crate::provider::ProviderKey::first(vec![1, 2, 3]));
        Form::new(
            Some(42),
            Tool::Codex,
            "Demo",
            &source,
            "",
            Language::Chinese,
        )
    }

    #[test]
    fn claude_role_choices_keep_custom_names_and_context_flags_on_reopen() {
        let mut source = Managed::new(Tool::Claude);
        source.model = "shared[1m]".into();
        let mut form = Form::new(None, Tool::Claude, "", &source, "", Language::English);
        assert_eq!(form.get(Field::Model), "shared");
        assert!(form.one_m.contains(&Field::Model));
        form.roles_open = true;
        let role = Field::Role(ClaudeRole::Opus, RolePart::Request);
        let label = Field::Role(ClaudeRole::Opus, RolePart::Label);
        form.active = role;
        form.insert("base[1M]").unwrap();
        assert_eq!(form.get(label), "base");
        assert_eq!(form.get(role), "base");
        form.active = label;
        form.fields.get_mut(&label).unwrap().select_all();
        form.insert("Custom name").unwrap();
        form.replace_models(vec!["replacement".into()]);
        form.select(0);
        assert_eq!(form.get(label), "Custom name");
        assert_eq!(form.request_value(role), "replacement[1M]");
        let saved = form.managed().unwrap();
        let mut restored = Form::new(None, Tool::Claude, "", &saved, "", Language::English);
        assert_eq!(restored.get(label), "Custom name");
        assert_eq!(restored.request_value(role), "replacement[1M]");
        restored.fill_roles();
        let saved = restored.managed().unwrap();
        assert_eq!(saved.claude_roles[ClaudeRole::Opus.key()], "shared[1M]");
        assert_eq!(saved.claude_roles[ClaudeRole::Haiku.key()], "shared");
        assert_eq!(saved.claude_roles[ClaudeRole::Subagent.key()], "shared");
        assert_eq!(saved.claude_roles.len(), 9);
        assert!(
            saved
                .preview_draft(Tool::Claude, 1, "", Language::English)
                .is_ok()
        );
    }

    #[test]
    fn folded_fields_and_invalidated_remote_models_do_not_capture_input() {
        let mut f = form();
        f.active = Field::Notes;
        f.next_field(false);
        assert_eq!(f.active, Field::Name);
        f.next_field(true);
        assert_eq!(f.active, Field::Notes);
        f.next_field(true);
        assert_eq!(f.active, Field::Document);
        assert!(!f.visible(Field::Common));
        f.local_models = vec![("configured".into(), "Local")];
        f.replace_models(vec!["fetched".into()]);
        assert_eq!(f.models, ["fetched"]);
        f.active = Field::Url;
        f.insert("v").unwrap();
        assert_eq!(f.models, ["configured"]);
        assert_eq!(f.group("configured"), "Local");
        f.previewing = true;
        let url = f.value(Field::Url);
        f.insert("not-edited").unwrap();
        assert_eq!(f.value(Field::Url), url);
    }

    #[test]
    fn model_picker_prefers_endpoint_and_recovers_from_an_unmatched_query() {
        let mut f = form();
        f.active = Field::Model;
        f.local_models.push(("local".into(), "Price"));
        f.replace_models(vec!["GPT-A".into(), "GPT-A".into(), "other".into()]);
        assert_eq!(f.models, ["GPT-A", "other"]);
        f.insert("gpt").unwrap();
        f.refresh_choices(true);
        assert_eq!(f.models, ["GPT-A"]);
        f.insert("-missing").unwrap();
        f.refresh_choices(true);
        assert_eq!(f.models, ["GPT-A", "other"]);
        f.replace_models(Vec::new());
        assert_eq!(f.models, ["gpt-missing", "local"]);
    }

    #[test]
    fn http_consent_expires_when_editing_the_endpoint() {
        let mut f = form();
        f.active = Field::Url;
        f.insert("http://example.invalid:8080/v1").unwrap();
        f.active = Field::Key;
        f.insert("synthetic").unwrap();
        assert!(f.http_warning() && !f.can_fetch());
        f.allow_http = true;
        assert!(f.can_fetch() && f.managed().unwrap().allow_http);
        f.active = Field::Url;
        f.insert("/changed").unwrap();
        assert!(!f.allow_http && !f.can_fetch() && f.key.value.is_empty());
    }

    #[test]
    fn changing_endpoint_clears_the_draft_key_and_invalidates_model_requests() {
        let mut f = form();
        assert!(f.can_fetch());
        assert!(f.key.value.is_empty());
        assert!(f.managed().unwrap().keys.is_empty());
        f.active = Field::Key;
        f.insert("synthetic").unwrap();
        assert!(f.get(Field::Key).is_empty());
        assert!(f.managed().unwrap().keys.is_empty());
        f.models.push("old".into());
        f.fetching = Some(Arc::new(()));
        f.active = Field::Url;
        f.insert("https://two.example.invalid/v1").unwrap();
        assert!(f.models.is_empty() && f.fetching.is_none());
        assert!(f.key.value.is_empty());
        assert!(f.needs_new_key() && !f.can_fetch());
        f.remove_key = true;
        assert!(!f.needs_new_key() && !f.can_fetch());
        assert!(matches!(f.key_change(), KeyChange::Remove));
        f.active = Field::Key;
        f.insert("new-synthetic").unwrap();
        assert!(f.can_fetch() && !f.remove_key);
        assert!(f.insert("two words").is_err());
        f.key.select_all();
        f.edit("delete");
        assert!(!f.can_fetch());
    }

    #[test]
    fn mapping_rows_validate_and_choose_models_without_overwriting_the_main_model() {
        let mut f = form();
        f.add_mapping();
        assert!(f.managed().is_err());
        f.insert("源模型").unwrap();
        f.next_field(false);
        f.models = vec!["target".to_owned()];
        f.select(0);
        assert_eq!(f.get(Field::Model), "");
        let m = f.managed().unwrap();
        assert_eq!(m.mapping, r#"{"源模型":"target"}"#);
        let mut reopened = Form::new(Some(42), Tool::Codex, "Demo", &m, "", Language::Chinese);
        reopened.add_mapping();
        reopened.insert("源模型").unwrap();
        reopened.next_field(false);
        reopened.insert("other").unwrap();
        assert!(reopened.managed().is_err());
        reopened.remove_mapping(0);
        assert_eq!(reopened.managed().unwrap().mapping, r#"{"源模型":"other"}"#);
        reopened.remove_mapping(1);
        assert_eq!(reopened.managed().unwrap().mapping, "{}");
    }

    #[test]
    fn multiline_paste_roundtrips_real_and_escaped_line_breaks() {
        let mut f = form();
        f.active = Field::Common;
        f.insert("model_reasoning_effort = \"high\"\r\n# 中文↵\t\\n")
            .unwrap();
        assert_eq!(
            f.value(Field::Common),
            "model_reasoning_effort = \"high\"\n# 中文↵\t\\n"
        );
        f.models = vec!["source".into()];
        f.select(0);
        let m = f.managed().unwrap();
        assert_eq!(m.mapping, "{}");
        assert_eq!(m.model, "source");
        assert_eq!(m.protocol, "responses");
        let claude = Managed::new(Tool::Claude);
        let mut f = Form::new(None, Tool::Claude, "", &claude, "", Language::English);
        f.active = Field::Document;
        f.codes
            .get_mut(&Field::Document)
            .unwrap()
            .buffer
            .select_all();
        f.insert("{\n  \"effortLevel\": \"high\"\n}").unwrap();
        assert_eq!(
            f.managed().unwrap().document,
            "{\n  \"effortLevel\": \"high\"\n}"
        );
        assert_eq!(f.managed().unwrap().protocol, "anthropic_messages");
        assert!(!f.can_fetch());
    }

    #[test]
    fn generated_documents_follow_the_form_until_manual_input() {
        let mut f = form();
        f.active = Field::Model;
        f.insert("unit-model").unwrap();
        let generated = f.value(Field::Document);
        assert!(generated.contains("unit-model") && generated.contains("one.example.invalid"));
        f.active = Field::Document;
        f.insert("# 中文注释\n").unwrap();
        let manual = f.value(Field::Document);
        f.active = Field::Model;
        f.models = vec!["different".into()];
        f.select(0);
        assert_eq!(f.value(Field::Document), manual);
        let d = f.codes.get_mut(&Field::Document).unwrap();
        d.buffer.history(false);
        assert_eq!(d.raw(), generated);
        d.buffer.history(true);
        assert_eq!(d.raw(), manual);
        d.buffer.mark_saved();
        assert!(!d.buffer.dirty());
        d.buffer.history(false);
        assert!(d.buffer.dirty());
        let mut claude = Form::new(
            None,
            Tool::Claude,
            "",
            &Managed::new(Tool::Claude),
            "",
            Language::Chinese,
        );
        claude.active = Field::Model;
        claude.insert("unit").unwrap();
        claude.fill_roles();
        let parsed: serde_json::Value = serde_json::from_str(claude.get(Field::Document)).unwrap();
        assert_eq!(parsed["env"]["ANTHROPIC_MODEL"], "unit");
        assert_eq!(parsed["env"]["CLAUDE_CODE_SUBAGENT_MODEL"], "unit");
        assert_eq!(parsed["api_format"], "anthropic");
    }
}
