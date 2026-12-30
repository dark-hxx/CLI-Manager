mod fields;
mod settings;

use super::{
    Connections, Endpoint, ProjectProxy, Proxy, Tool,
    proxy::{self, Issue, Parts},
};
use crate::{
    find::Line,
    settings::Section,
    workspace::{Page, Workspace},
};
use gpui::{ClipboardItem, Context, Keystroke, ScrollHandle, prelude::*};
use std::{sync::Arc, time::Duration};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Mode {
    #[default]
    Inherit,
    Custom,
    Direct,
    Global,
    System,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Scope {
    #[default]
    Global,
    Agent(usize),
    Project,
}

impl Scope {
    fn id(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
            Self::Agent(index) => Tool::CLIS[index].command(),
        }
    }
}

#[derive(Default)]
pub(crate) struct ProxyDraft {
    pub(crate) mode: Mode,
    pub(crate) expanded: bool,
    scheme: &'static str,
    fields: [Line; 5],
    auth: bool,
    reveal: bool,
    locked: bool,
    focus: Option<usize>,
    protocol_open: bool,
    error: Option<Issue>,
    testing: Option<Arc<()>>,
    latency: Option<u128>,
    original: Option<(Mode, Parts)>,
}

impl ProxyDraft {
    pub(crate) fn project(proxy: &ProjectProxy) -> Self {
        match proxy {
            ProjectProxy::Custom(endpoint) => Self::load(Mode::Custom, Some(endpoint)),
            ProjectProxy::Follow => Self::load(Mode::Inherit, None),
            ProjectProxy::Direct => Self::load(Mode::Direct, None),
            ProjectProxy::Global => Self::load(Mode::Global, None),
            ProjectProxy::System => Self::load(Mode::System, None),
        }
    }

    fn rule(proxy: &Proxy) -> Self {
        match proxy {
            Proxy::Disabled(endpoint) => Self::load(Mode::Inherit, Some(endpoint)),
            Proxy::Custom(endpoint) => Self::load(Mode::Custom, Some(endpoint)),
            Proxy::Direct => Self::load(Mode::Direct, None),
            Proxy::Inherit => Self::load(Mode::Inherit, None),
        }
    }

    fn load(mode: Mode, endpoint: Option<&Endpoint>) -> Self {
        let mut draft = Self {
            mode,
            scheme: "http",
            ..Default::default()
        };
        if let Some(endpoint) = endpoint {
            let mut parts = Parts {
                scheme: "http",
                ..Default::default()
            };
            if !endpoint.url.is_empty() {
                if let Some(parsed) = endpoint.full_url().ok().and_then(|url| Parts::parse(&url)) {
                    parts = parsed;
                } else {
                    parts = Parts::parse(&endpoint.url).unwrap_or(parts);
                    draft.error = Some(Issue::Auth);
                    draft.locked = true;
                }
            }
            parts.bypass.clone_from(&endpoint.bypass);
            draft.fill(parts);
        }
        draft.original = Some((mode, draft.parts()));
        draft
    }

    fn fill(&mut self, parts: Parts) {
        self.auth = parts.has_auth() || self.locked;
        self.reveal = false;
        self.scheme = parts.scheme;
        self.fields = [
            parts.host,
            parts.port,
            parts.user,
            parts.password,
            parts.bypass,
        ]
        .map(Line::from_text);
    }

    fn parts(&self) -> Parts {
        let value = |index: usize| self.fields[index].query.clone();
        Parts {
            scheme: self.scheme,
            host: value(0),
            port: value(1),
            user: value(2),
            password: value(3),
            bypass: value(4),
        }
    }

    fn dirty(&self) -> bool {
        self.original.as_ref().is_some_and(|(mode, parts)| {
            self.mode != *mode
                || self.scheme != parts.scheme
                || self.fields[0].query.trim() != parts.host
                || self.fields[1].query.trim() != parts.port
                || self.fields[2].query != parts.user
                || self.fields[3].query != parts.password
                || self.fields[4].query.trim() != parts.bypass
        })
    }

    fn seal(&self) -> Result<Endpoint, Issue> {
        if self.locked {
            return Err(Issue::Auth);
        }
        self.parts().seal()
    }

    pub(crate) fn project_rule(&mut self) -> Result<ProjectProxy, ()> {
        Ok(match self.mode {
            Mode::Inherit => ProjectProxy::Follow,
            Mode::Direct => ProjectProxy::Direct,
            Mode::Global => ProjectProxy::Global,
            Mode::System => ProjectProxy::System,
            Mode::Custom => ProjectProxy::Custom(self.seal().map_err(|issue| {
                self.expanded = true;
                self.error = Some(issue);
            })?),
        })
    }

    fn reset_feedback(&mut self) {
        self.testing = None;
        self.latency = None;
        self.error = self.locked.then_some(Issue::Auth);
    }

    pub(crate) fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.blur();
        self.reset_feedback();
    }

    pub(crate) fn blur(&mut self) {
        self.focus = None;
        self.protocol_open = false;
        self.reveal = false;
    }

    fn focus(&mut self, index: usize) {
        self.focus = Some(index);
        self.protocol_open = false;
        self.fields[index].select_all();
    }

    pub(crate) fn insert(&mut self, text: &str) -> bool {
        let Some(index) = self.focus else {
            return false;
        };
        self.reset_feedback();
        if index == 0 && text.contains("://") {
            if let Some(mut parts) = Parts::parse(text) {
                parts.bypass.clone_from(&self.fields[4].query);
                self.locked = false;
                self.fill(parts);
                self.reset_feedback();
            } else {
                self.fields[0] = Line::default();
                self.error = Some(Issue::Invalid);
            }
            return true;
        }
        let field = &mut self.fields[index];
        let max = [1024, 6, 4096, 4096, 4096][index];
        let input = if index == 1 {
            text.chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
        } else {
            text.to_owned()
        };
        if input.is_empty() {
            return true;
        }
        if input.chars().any(char::is_control) || input.len() + field.retained(str::len) > max {
            self.error = Some(if index == 1 {
                Issue::Port
            } else {
                Issue::Invalid
            });
            return true;
        }
        field.insert(&input, max);
        if matches!(index, 2 | 3) {
            self.locked = false;
            self.error = None;
        }
        true
    }

    pub(crate) fn key(&mut self, key: &Keystroke, cx: &mut Context<Workspace>) -> bool {
        let ctrl = key.modifiers.control;
        let name = key.key.as_str();
        if name == "escape" && self.protocol_open {
            self.protocol_open = false;
            return true;
        }
        let Some(index) = self.focus else {
            return false;
        };
        let field = &mut self.fields[index];
        match name {
            "tab" => {
                let mut next = (index + if key.modifiers.shift { 4 } else { 1 }) % 5;
                if !self.auth && (2..=3).contains(&next) {
                    next = if key.modifiers.shift { 1 } else { 4 };
                }
                self.focus(next);
            }
            "a" if ctrl => field.select_all(),
            "c" if ctrl && field.selected() && index != 3 => {
                cx.write_to_clipboard(ClipboardItem::new_string(field.selected_text().to_owned()))
            }
            "v" if ctrl => {
                if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.insert(&value);
                }
            }
            "left" | "right" | "home" | "end" => field.edit(name),
            "backspace" | "delete" => {
                field.edit(name);
                self.reset_feedback();
            }
            _ => return ctrl,
        }
        true
    }
}

#[derive(Default)]
pub(crate) struct ProxyPanel {
    global: ProxyDraft,
    agents: [ProxyDraft; Tool::CLIS.len()],
    selected: usize,
    filtered: bool,
    copy: Option<Scope>,
    scroll: ScrollHandle,
}

impl ProxyPanel {
    pub(crate) fn new(data: &Connections) -> Self {
        let agents = Tool::CLIS.map(|tool| ProxyDraft::rule(data.rule(Some(tool))));
        let selected = agents
            .iter()
            .position(|draft| draft.mode != Mode::Inherit)
            .unwrap_or(0);
        Self {
            global: ProxyDraft::rule(&data.global),
            agents,
            selected,
            ..Default::default()
        }
    }

    pub(crate) fn blur(&mut self) {
        self.global.blur();
        self.agents[self.selected].blur();
        self.copy = None;
    }

    pub(super) fn insert(&mut self, text: &str) {
        if !self.global.insert(text) {
            self.agents[self.selected].insert(text);
        }
    }
}

impl Workspace {
    fn proxy_mut(&mut self, scope: Scope) -> Option<&mut ProxyDraft> {
        match scope {
            Scope::Project => self
                .editor
                .as_mut()
                .filter(|editor| !editor.pending_proxy())
                .map(|editor| &mut editor.proxy),
            Scope::Global => Some(&mut self.proxy_panel.global),
            Scope::Agent(index) => Some(&mut self.proxy_panel.agents[index]),
        }
    }

    pub(crate) fn proxy_insert(&mut self, text: &str) -> bool {
        if self.page != Page::Settings || self.section != Section::Proxy {
            return false;
        }
        self.proxy_panel.insert(text);
        true
    }

    pub(crate) fn proxy_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Settings || self.section != Section::Proxy {
            return false;
        }
        let panel = &mut self.proxy_panel;
        let selected = panel.selected;
        if key.key == "escape" && panel.copy.take().is_some() {
            cx.notify();
            return true;
        }
        let scope = if panel.global.focus.is_some() {
            Scope::Global
        } else {
            Scope::Agent(selected)
        };
        if key.key == "enter" || (key.key == "s" && key.modifiers.control) {
            self.save_proxy(scope, None, cx);
            return true;
        }
        if panel.global.key(key, cx) || panel.agents[selected].key(key, cx) {
            cx.notify();
            return true;
        }
        if key.key == "tab" {
            if panel.global.expanded {
                panel.global.focus(0);
            } else if panel.agents[selected].mode == Mode::Custom {
                panel.agents[selected].focus(0);
            } else {
                panel.selected = (selected
                    + if key.modifiers.shift {
                        Tool::CLIS.len() - 1
                    } else {
                        1
                    })
                    % Tool::CLIS.len();
            }
            cx.notify();
            return true;
        }
        false
    }

    fn save_proxy(&mut self, scope: Scope, toggle: Option<bool>, cx: &mut Context<Self>) {
        if !self.preedit.is_empty() || !self.provider_writable(cx) {
            return;
        }
        let panel = &mut self.proxy_panel;
        let data = &mut self.prefs.connections;
        let (draft, tool) = match scope {
            Scope::Global => (&mut panel.global, None),
            Scope::Agent(index) => (&mut panel.agents[index], Some(Tool::CLIS[index])),
            Scope::Project => return,
        };
        if toggle.is_none() && !draft.dirty() && draft.error.is_none() {
            if self.storage_error.is_some() {
                self.save_provider_change(
                    self.t("代理配置已保存", "Proxy settings saved").into(),
                    cx,
                );
            }
            return;
        }
        let enabled = toggle.unwrap_or(draft.mode == Mode::Custom);
        let result = if enabled {
            draft.seal().map(Proxy::Custom)
        } else if tool.is_some() {
            Ok(if draft.mode == Mode::Direct {
                Proxy::Direct
            } else {
                Proxy::Inherit
            })
        } else if toggle == Some(false) {
            match (draft.seal(), &data.global) {
                (Ok(endpoint), _) => Ok(Proxy::Disabled(endpoint)),
                (_, Proxy::Custom(endpoint)) => Ok(Proxy::Disabled(endpoint.clone())),
                _ => Ok(Proxy::Inherit),
            }
        } else if draft.fields[0].query.trim().is_empty() && draft.fields[1].query.is_empty() {
            Ok(Proxy::Disabled(Endpoint {
                bypass: draft.fields[4].query.trim().into(),
                ..Default::default()
            }))
        } else {
            draft.seal().map(Proxy::Disabled)
        };
        let rule = match result {
            Err(issue) => {
                draft.error = Some(issue);
                draft.expanded = true;
                cx.notify();
                return;
            }
            Ok(rule) => rule,
        };
        let open = draft.expanded;
        *draft = ProxyDraft::rule(&rule);
        draft.expanded = open;
        if let Some(tool) = tool {
            if matches!(rule, Proxy::Inherit) {
                data.cli.remove(tool.proxy_id());
            } else {
                data.cli.insert(tool.proxy_id().into(), rule);
            }
        } else {
            data.global = rule;
        }
        self.save_provider_change(self.t("代理配置已保存", "Proxy settings saved").into(), cx);
        cx.notify();
    }

    fn test_proxy(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let Some(draft) = self.proxy_mut(scope) else {
            return;
        };
        if draft.testing.is_some() {
            return;
        }
        draft.reset_feedback();
        let parts = draft.parts();
        let address = match parts.address() {
            Ok(address) => address,
            Err(issue) => {
                draft.error = Some(issue);
                cx.notify();
                return;
            }
        };
        let Some(parsed) = Parts::parse(&address) else {
            return;
        };
        let token = Arc::new(());
        draft.testing = Some(token.clone());
        cx.notify();
        let task = cx.background_spawn(async move {
            proxy::test_connection(&parsed.host, parsed.port.parse().unwrap_or_default())
        });
        let timeout = cx.background_executor().timer(Duration::from_secs(3));
        let deadline = token.clone();
        cx.spawn(async move |this, cx| {
            timeout.await;
            let _ = this.update(cx, |ui, cx| {
                ui.finish_proxy_test(scope, &deadline, Err(Issue::Timeout), cx)
            });
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| ui.finish_proxy_test(scope, &token, result, cx));
        })
        .detach();
    }

    fn finish_proxy_test(
        &mut self,
        scope: Scope,
        token: &Arc<()>,
        result: Result<u128, Issue>,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.proxy_mut(scope)
            && draft
                .testing
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, token))
        {
            draft.testing = None;
            match result {
                Ok(latency) => draft.latency = Some(latency),
                Err(issue) => draft.error = Some(issue),
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_proxy_rejects_incomplete_drafts_and_never_reuses_old_endpoint() {
        let mut draft = ProxyDraft::project(&ProjectProxy::Follow);
        draft.set_mode(Mode::Custom);
        assert!(draft.project_rule().is_err());
        assert!(draft.expanded);
        draft.focus(0);
        draft.insert("socks5h://[::1]:8000");
        draft.focus(4);
        draft.insert("test.invalid");
        let project = draft.project_rule().unwrap();
        let mut restored = ProxyDraft::project(&project);
        assert_eq!(restored.scheme, "socks5h");
        assert_eq!(restored.fields[0].query, "::1");
        assert_eq!(restored.fields[4].query, "test.invalid");
        restored.testing = Some(Arc::new(()));
        restored.focus(1);
        restored.insert("65536");
        assert!(restored.testing.is_none());
        assert!(restored.project_rule().is_err());
        restored.set_mode(Mode::Direct);
        assert_eq!(restored.project_rule().unwrap(), ProjectProxy::Direct);
        restored.set_mode(Mode::Inherit);
        assert_eq!(restored.project_rule().unwrap(), ProjectProxy::Follow);
    }

    #[test]
    fn proxy_paste_splits_auth_without_including_credentials_in_display() {
        let mut draft = ProxyDraft::rule(&Proxy::Inherit);
        draft.focus(0);
        draft.insert("https://guest:pass%40word@example.invalid");
        assert!(draft.auth && !draft.reveal && draft.dirty());
        assert_eq!(draft.parts().address().unwrap(), "https://example.invalid");
        assert_eq!(draft.fields[1].query, "443");
        assert_eq!(draft.fields[2].query, "guest");
        assert_eq!(draft.fields[3].query, "pass@word");
        assert!(
            crate::find::hide(&draft.fields[3].query)
                .chars()
                .all(|ch| ch == '•')
        );
        draft.insert("http://localhost:9000");
        assert!(!draft.auth && !draft.parts().has_auth());
    }
}
