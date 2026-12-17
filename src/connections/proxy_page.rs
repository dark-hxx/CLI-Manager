//! 草稿按目标隔离。只在显式保存/切换全局开关时写入设置，预览不改变启动环境。
#[cfg(test)]
mod tests;
mod view;

use super::{Connections, Language, Proxy, Tool, endpoint::Endpoint};
use crate::workspace::Workspace;
use gpui::{Context, Keystroke, ScrollHandle};

type Target = Option<Tool>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Inherit,
    Custom,
    Direct,
}

impl Mode {
    fn of(rule: &Proxy) -> Self {
        match rule {
            Proxy::Inherit => Self::Inherit,
            Proxy::Custom { .. } => Self::Custom,
            Proxy::Direct => Self::Direct,
        }
    }
}

struct Draft {
    mode: Mode,
    endpoint: Endpoint,
    error: Option<&'static str>,
    locked: bool,
}

impl Draft {
    fn global(data: &Connections, lang: Language) -> Self {
        let mut draft = Self::load(data.rule(None), lang);
        if !data.pending_bypass.is_empty() {
            draft.endpoint.load_pending_bypass(&data.pending_bypass);
        }
        draft
    }

    fn load(rule: &Proxy, lang: Language) -> Self {
        let fields = Endpoint::from_rule(rule, lang);
        let locked = fields.is_err();
        let (endpoint, error) = match fields {
            Ok(value) => (value, None),
            Err(e) => (Endpoint::default(), Some(e)),
        };
        Self {
            mode: Mode::of(rule),
            endpoint,
            error,
            locked,
        }
    }

    fn dirty(&self, rule: &Proxy) -> bool {
        self.mode != Mode::of(rule) || self.endpoint.changed()
    }

    fn rule(&self, global: bool, enabled: bool, lang: Language) -> Result<Proxy, &'static str> {
        if !global {
            match self.mode {
                Mode::Inherit => return Ok(Proxy::Inherit),
                Mode::Direct => return Ok(Proxy::Direct),
                Mode::Custom => {}
            }
        }
        if self.locked && (!self.endpoint.changed() || self.endpoint.is_blank()) {
            return Err(lang.t(
                "无法读取旧配置，请重新填写代理",
                "Cannot read the saved proxy. Re-enter its details.",
            ));
        }
        if global && !enabled && self.endpoint.is_blank() {
            return Ok(Proxy::Inherit);
        }
        self.endpoint.rule(lang)
    }
}

struct CopyMenu {
    target: Target,
    sources: Vec<(Target, String, bool)>,
    cursor: usize,
    scroll: ScrollHandle,
}

pub(crate) struct ProxyPage {
    global: Draft,
    agents: Vec<(Tool, Draft)>,
    selected: Tool,
    expanded: bool,
    overrides: bool,
    editing: Target,
    menu: Option<CopyMenu>,
    scroll: ScrollHandle,
}

impl ProxyPage {
    fn new(data: &Connections, lang: Language) -> Self {
        let selected = Tool::CLIS
            .into_iter()
            .find(|&t| !matches!(data.rule(Some(t)), Proxy::Inherit))
            .unwrap_or(Tool::CLIS[0]);
        let global = Draft::global(data, lang);
        Self {
            expanded: global.locked,
            global,
            agents: Tool::CLIS
                .into_iter()
                .map(|t| (t, Draft::load(data.rule(Some(t)), lang)))
                .collect(),
            selected,
            editing: Some(selected),
            overrides: false,
            menu: None,
            scroll: ScrollHandle::new(),
        }
    }

    fn draft(&self, target: Target) -> Option<&Draft> {
        match target {
            None => Some(&self.global),
            Some(tool) => self.agents.iter().find(|(t, _)| *t == tool).map(|(_, d)| d),
        }
    }

    fn draft_mut(&mut self, target: Target) -> Option<&mut Draft> {
        match target {
            None => Some(&mut self.global),
            Some(tool) => self
                .agents
                .iter_mut()
                .find(|(t, _)| *t == tool)
                .map(|(_, d)| d),
        }
    }

    fn visible(&self, tool: Tool, draft: &Draft, data: &Connections) -> bool {
        !self.overrides
            || tool == self.selected
            || draft.mode != Mode::Inherit
            || !matches!(data.rule(Some(tool)), Proxy::Inherit)
    }

    fn blur(&mut self) {
        self.menu = None;
        self.global.endpoint.blur();
        for (_, draft) in &mut self.agents {
            draft.endpoint.blur();
        }
    }

    fn select(&mut self, tool: Tool) {
        self.blur();
        self.selected = tool;
        self.editing = Some(tool);
    }

    fn configure(&mut self, open: bool) {
        self.blur();
        self.expanded = open;
        self.editing = if open { None } else { Some(self.selected) };
        if open {
            self.scroll.set_offset(Default::default());
        }
    }

    fn copy_menu(&mut self, target: Target) {
        self.blur();
        let sources = std::iter::once((None, &self.global))
            .chain(self.agents.iter().map(|(t, d)| (Some(*t), d)))
            .filter(|(t, d)| *t != target && (t.is_none() || d.mode == Mode::Custom))
            .filter_map(|(t, d)| d.endpoint.preview().map(|(url, auth)| (t, url, auth)))
            .collect();
        self.menu = Some(CopyMenu {
            target,
            sources,
            cursor: 0,
            scroll: ScrollHandle::new(),
        });
    }

    fn copy_choice(&mut self, index: usize) -> Option<Target> {
        let menu = self.menu.take()?;
        let source = menu.sources.get(index)?.0;
        let target = menu.target;
        let mut endpoint = std::mem::take(&mut self.draft_mut(target)?.endpoint);
        endpoint.copy_from(&self.draft(source)?.endpoint);
        let dest = self.draft_mut(target)?;
        dest.endpoint = endpoint;
        if target.is_some() {
            dest.mode = Mode::Custom;
        }
        dest.error = None;
        self.editing = target;
        Some(source)
    }

    fn focused(&self) -> Option<Target> {
        let target = self.editing;
        let d = self.draft(target)?;
        let visible = if target.is_none() {
            self.expanded
        } else {
            target == Some(self.selected) && d.mode == Mode::Custom
        };
        (visible && d.endpoint.focused()).then_some(target)
    }

    fn apply(
        &mut self,
        data: &mut Connections,
        target: Target,
        toggle: Option<bool>,
        lang: Language,
    ) -> Result<(), &'static str> {
        let enabled = toggle.unwrap_or_else(|| data.global_enabled());
        let draft = self
            .draft(target)
            .ok_or(lang.t("目标已变更", "Target changed"))?;
        let rule = match draft.rule(target.is_none(), enabled, lang) {
            Ok(Proxy::Inherit) if toggle == Some(false) && data.global_enabled() => {
                // 关闭开关保留上次地址；清空要在停用后显式保存。
                data.rule(None).clone()
            }
            Ok(rule) => rule,
            Err(_) if toggle == Some(false) => data.rule(None).clone(),
            Err(e) => return Err(e),
        };
        let mut next = data.clone();
        if let Some(tool) = target {
            next.set_agent(tool, rule);
        } else {
            next.set_global(enabled, rule);
            if matches!(next.global, Proxy::Inherit) {
                next.pending_bypass = draft.endpoint.bypass().into();
            }
        }
        if !next.valid() {
            return Err(lang.t(
                "代理配置无效，请检查地址和绕过列表。",
                "Check the proxy address and bypass list.",
            ));
        }
        *data = next;
        self.reset(target, data, lang);
        Ok(())
    }

    fn reset(&mut self, target: Target, data: &Connections, lang: Language) {
        self.blur();
        if let Some(d) = self.draft_mut(target) {
            *d = if target.is_none() {
                Draft::global(data, lang)
            } else {
                Draft::load(data.rule(target), lang)
            };
        }
    }
}

impl Workspace {
    pub(crate) fn open_proxy_settings(&mut self) {
        self.proxy_editor = Some(ProxyPage::new(&self.prefs.connections, self.lang()));
    }

    pub(super) fn endpoint(&self, target: Target) -> Option<&Endpoint> {
        Some(&self.proxy_editor.as_ref()?.draft(target)?.endpoint)
    }

    pub(super) fn endpoint_mut(&mut self, target: Target) -> Option<&mut Endpoint> {
        Some(&mut self.proxy_editor.as_mut()?.draft_mut(target)?.endpoint)
    }

    pub(super) fn clear_proxy_error(&mut self, target: Target) {
        if let Some(draft) = self
            .proxy_editor
            .as_mut()
            .and_then(|page| page.draft_mut(target))
            && !draft.locked
        {
            draft.error = None;
        }
    }

    pub(super) fn blur_other_endpoint(&mut self, target: Target) {
        let Some(page) = &mut self.proxy_editor else {
            return;
        };
        page.menu = None;
        page.editing = target;
        if target.is_some() {
            page.global.endpoint.blur();
        }
        for (t, d) in &mut page.agents {
            if Some(*t) != target {
                d.endpoint.blur();
            }
        }
    }

    fn copy_proxy(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(source) = self
            .proxy_editor
            .as_mut()
            .and_then(|page| page.copy_choice(index))
        {
            let name = source.map_or(self.t("全局代理", "Global proxy"), Tool::agent_label);
            self.show(
                format!(
                    "{} · {}",
                    name,
                    self.t(
                        "已复制代理配置，请确认后保存",
                        "Proxy copied. Review and save."
                    )
                ),
                cx,
            );
        }
        cx.notify();
    }

    fn save_proxy(&mut self, target: Target, toggle: Option<bool>, cx: &mut Context<Self>) {
        if !self.preedit.is_empty() || !self.provider_writable(cx) {
            return;
        }
        let lang = self.lang();
        let Some(page) = &mut self.proxy_editor else {
            return;
        };
        match page.apply(&mut self.prefs.connections, target, toggle, lang) {
            Ok(()) => {
                let title = target.map_or(self.t("全局代理", "Global proxy"), Tool::agent_label);
                self.save_provider_change(
                    format!(
                        "{} · {}",
                        title,
                        self.t("代理配置已保存", "Proxy settings saved")
                    ),
                    cx,
                );
            }
            Err(e) => {
                if target.is_none() {
                    page.configure(true);
                }
                if let Some(draft) = page.draft_mut(target) {
                    draft.error = Some(e);
                }
                self.show(e, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn proxy_insert(&mut self, input: &str) -> bool {
        let Some(page) = &mut self.proxy_editor else {
            return false;
        };
        let Some(target) = page.focused() else {
            return false;
        };
        if let Some(draft) = page.draft_mut(target)
            && draft.endpoint.insert(input)
        {
            draft.error = None;
            return true;
        }
        false
    }

    pub(super) fn proxy_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(page) = &mut self.proxy_editor else {
            return false;
        };
        let name = key.key.as_str();
        if let Some(menu) = &mut page.menu {
            match name {
                "escape" => page.menu = None,
                "up" | "down" if !menu.sources.is_empty() => {
                    let n = menu.sources.len();
                    menu.cursor = (menu.cursor + if name == "up" { n - 1 } else { 1 }) % n;
                    menu.scroll.scroll_to_item(menu.cursor);
                }
                "enter" if !menu.sources.is_empty() => {
                    let index = menu.cursor;
                    self.copy_proxy(index, cx);
                }
                _ => {}
            }
            cx.notify();
            return true;
        }
        let target = page.editing;
        let focused = page.focused().is_some();
        if focused && self.endpoint_key(target, key, cx) {
            return true;
        }
        if (key.modifiers.control && name == "s") || (focused && name == "enter") {
            if self
                .proxy_editor
                .as_ref()
                .and_then(|p| p.draft(target))
                .is_some_and(|d| d.dirty(self.prefs.connections.rule(target)) || d.error.is_some())
            {
                self.save_proxy(target, None, cx);
            }
            return true;
        }
        false
    }
}
