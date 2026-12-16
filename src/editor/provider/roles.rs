use super::{ClaudeRole, Field, Form, Line, Managed, RolePart, Tool, strip_one_m};
use crate::model::Settings;

impl Form {
    pub(super) fn load_roles(&mut self, source: &Managed) {
        self.load_request(Field::Model, &source.model);
        for role in ClaudeRole::ALL {
            let request = source
                .claude_roles
                .get(role.key())
                .map_or("", String::as_str);
            self.load_request(Field::Role(role, RolePart::Request), request);
            if let Some(name) = role.label_key() {
                let label = source.claude_roles.get(&name).cloned().unwrap_or_default();
                self.fields
                    .insert(Field::Role(role, RolePart::Label), Line::from_text(label));
            }
        }
    }

    fn load_request(&mut self, field: Field, value: &str) {
        let bare = strip_one_m(value);
        if bare != value {
            self.one_m.insert(field);
        }
        self.fields.insert(field, Line::from_text(bare.into()));
    }

    pub(super) fn request_value(&self, field: Field) -> String {
        let mut value = self.value(field);
        if self.one_m.contains(&field) && !value.is_empty() {
            value.push_str("[1M]");
        }
        value
    }

    pub(super) fn store_roles(&self, data: &mut Managed) {
        for role in ClaudeRole::ALL {
            let request = self.request_value(Field::Role(role, RolePart::Request));
            if !request.is_empty() {
                data.claude_roles.insert(role.key().into(), request);
            }
            if let Some(key) = role.label_key() {
                let label = self.value(Field::Role(role, RolePart::Label));
                if !label.is_empty() {
                    data.claude_roles.insert(key, label);
                }
            }
        }
    }

    pub(super) fn role_value(&self) -> Option<String> {
        (self.tool == Tool::Claude
            && matches!(
                self.active,
                Field::Model | Field::Role(_, RolePart::Request)
            ))
        .then(|| self.value(self.active))
    }

    pub(super) fn sync_role(&mut self, old: Option<String>) {
        let Some(old) = old else { return };
        let field = self.active;
        let input = self.value(field);
        let bare = strip_one_m(&input);
        if input != bare {
            if !matches!(field, Field::Role(ClaudeRole::Haiku, _)) {
                self.one_m.insert(field);
            }
            self.fields.insert(field, Line::from_text(bare.to_string()));
        }
        if bare.is_empty() {
            self.one_m.remove(&field);
        }
        if let Field::Role(role, _) = field {
            // 与原模型一致的显示名随模型更新；自定义显示名不被每次键入覆盖。
            let label = Field::Role(role, RolePart::Label);
            if let Some(current) = self.fields.get_mut(&label)
                && (current.query.is_empty() || current.query == old)
            {
                *current = Line::from_text(bare.to_string());
            }
        }
    }

    pub(super) fn seed(&self) -> Option<String> {
        std::iter::once(Field::Model)
            .chain(ClaudeRole::ALL.map(|role| Field::Role(role, RolePart::Request)))
            .map(|field| self.value(field))
            .find(|v| !v.is_empty())
    }

    pub(super) fn fill_roles(&mut self) {
        let Some(model) = self.seed() else { return };
        for role in ClaudeRole::ALL {
            let field = Field::Role(role, RolePart::Request);
            if let Some(label) = self.fields.get_mut(&Field::Role(role, RolePart::Label)) {
                *label = Line::from_text(model.clone());
            }
            self.fields.insert(field, Line::from_text(model.clone()));
        }
        self.showing = false;
        self.generate();
    }

    pub(super) fn suggest(&mut self, prefs: &Settings) {
        let mut seen = std::collections::HashSet::new();
        let mut add = |id: &str, group| {
            let id = if self.tool == Tool::Claude {
                strip_one_m(id)
            } else {
                id
            };
            if !id.is_empty() && seen.insert(id.to_owned()) {
                self.local_models.push((id.to_owned(), group));
            }
        };
        let hints: &[&str] = if self.tool == Tool::Claude {
            &["claude"]
        } else {
            &["gpt", "codex", "o1", "o3", "o4"]
        };
        let related = |id: &str| {
            let id = id.to_lowercase();
            hints.iter().any(|hint| id.contains(hint))
        };
        let matches = prefs.pricing.model_names().any(related);
        for model in prefs.pricing.model_names() {
            if crate::provider::model_name(model) && (!matches || related(model)) {
                add(model, self.lang.t("价格表", "Price table"));
            }
        }
        for provider in prefs
            .providers
            .iter()
            .filter(|item| item.tool == self.tool && Some(item.id) != self.id)
        {
            for model in provider.effective_models(prefs) {
                add(&model, self.lang.t("同类供应商", "Other providers"));
            }
        }
        self.replace_models(Vec::new());
    }

    pub(super) fn replace_models(&mut self, remote: Vec<String>) {
        let mut seen = std::collections::HashSet::new();
        self.remote.clear();
        for model in remote {
            let model = if self.tool == Tool::Claude {
                strip_one_m(&model)
            } else {
                model.as_str()
            };
            if !model.is_empty() && seen.insert(model.to_owned()) {
                self.remote.push(model.to_owned());
            }
        }
        self.refresh_choices(false);
    }

    pub(super) fn refresh_choices(&mut self, filter: bool) {
        // 已获取的非空列表是该端点的权威集合，不与本地推测结果混排。
        if self.remote.is_empty() {
            let mut seen = std::collections::HashSet::new();
            self.models = self
                .fields
                .iter()
                .filter(|(field, _)| field.model_choice())
                .map(|(_, line)| line.query.trim())
                .chain(self.local_models.iter().map(|(id, _)| id.as_str()))
                .filter(|id| crate::provider::model_name(id) && seen.insert(*id))
                .map(str::to_owned)
                .collect();
        } else {
            self.models.clone_from(&self.remote);
        }
        self.highlighted = 0;
        if filter {
            let query = self.value(self.active).to_lowercase();
            if let Some(index) = self.models.iter().position(|id| id.to_lowercase() == query) {
                self.highlighted = index;
            } else if !query.is_empty()
                && self
                    .models
                    .iter()
                    .any(|id| id.to_lowercase().contains(&query))
            {
                self.models.retain(|id| id.to_lowercase().contains(&query));
            }
            self.menu
                .scroll_to_item(self.highlighted, gpui::ScrollStrategy::Nearest);
        }
    }

    pub(super) fn group(&self, model: &str) -> &'static str {
        if !self.remote.is_empty() {
            return self.lang.t("接口", "Endpoint");
        }
        if self
            .fields
            .iter()
            .any(|(field, line)| field.model_choice() && line.query.trim() == model)
        {
            return self.lang.t("当前配置", "Configured");
        }
        self.local_models
            .iter()
            .find(|(id, _)| id == model)
            .map_or("", |(_, group)| *group)
    }
}
