//! Local-only selection. Each provider needs an individual grant as well as
//! the final submission; neither the list nor sealed keys go to the sidecar.
use super::{Popup, Workspace};
use crate::{
    model::{Language, Provider, Settings, Tool},
    plugins::{
        contributions::label,
        profile_import::{Import, PROFILE_LIMIT, profile_name},
    },
    provider::Readiness,
    style::*,
};
use anyhow::{Result, ensure};
use gpui::{Context, Div, FontWeight, Pixels, Size, div, prelude::*, px, rgb, rgba};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Consent {
    Off,
    Selected,
    Approved,
}

struct Candidate {
    id: u64,
    name: String,
    profile: String,
    stamp: Result<[u8; 32], &'static str>,
    consent: Consent,
}

fn check(prefs: &Settings, provider: &Provider, lang: Language) -> Result<[u8; 32], &'static str> {
    if !prefs.provider_enabled(provider.id) {
        return Err(lang.t("已停用", "Disabled"));
    }
    if provider.managed.is_none() || !provider.target.is_empty() {
        return Err(lang.t("非托管配置", "Unmanaged"));
    }
    match provider.readiness(prefs.common(provider.tool)) {
        Readiness::MissingEndpoint => return Err(lang.t("缺少地址", "Missing endpoint")),
        Readiness::MissingModel => return Err(lang.t("缺少模型", "Missing model")),
        Readiness::MissingKey => return Err(lang.t("无活动密钥", "No active key")),
        Readiness::InvalidReference => return Err(lang.t("无效引用", "Invalid reference")),
        Readiness::Ready => {}
    }
    Import::capture_selected(prefs, provider.tool, provider.id)
        .and_then(|i| i.stamp())
        .map_err(|_| lang.t("配置不兼容", "Incompatible settings"))
}

pub(super) struct Picker {
    tool: Tool,
    lang: Language,
    remaining: usize,
    rows: Vec<Candidate>,
}

impl Picker {
    pub(super) fn new(prefs: &Settings, tool: Tool, names: &[String], lang: Language) -> Self {
        let rows = prefs
            .providers
            .iter()
            .filter(|p| p.tool == tool)
            .map(|p| {
                let profile = profile_name(&p.name);
                let name = if label(&p.name, 256) {
                    p.name.clone()
                } else {
                    lang.t("名称无效", "Invalid name").into()
                };
                let stamp = if names.contains(&profile) {
                    Err(lang.t("Core 已有同名配置", "Name exists in Core"))
                } else {
                    check(prefs, p, lang)
                };
                Candidate {
                    id: p.id,
                    name,
                    profile,
                    stamp,
                    consent: Consent::Off,
                }
            })
            .collect();
        Self {
            tool,
            lang,
            remaining: PROFILE_LIMIT.saturating_sub(names.len()),
            rows,
        }
    }

    fn selected(&self) -> impl Iterator<Item = &Candidate> {
        self.rows.iter().filter(|p| p.consent != Consent::Off)
    }

    fn blocked(&self, candidate: &Candidate) -> Option<&'static str> {
        if let Err(reason) = candidate.stamp {
            return Some(reason);
        }
        if candidate.consent == Consent::Off {
            if self.selected().count() >= self.remaining {
                return Some(self.lang.t("无剩余额度", "No free slots"));
            }
            if self.selected().any(|p| p.profile == candidate.profile) {
                return Some(self.lang.t("已选择同名配置", "Name already selected"));
            }
        }
        None
    }

    fn toggle(&mut self, index: usize, grant: bool) {
        let Some(candidate) = self.rows.get(index) else {
            return;
        };
        if self.blocked(candidate).is_some() {
            return;
        }
        self.rows[index].consent = match (candidate.consent, grant) {
            (Consent::Off, false) | (Consent::Approved, true) => Consent::Selected,
            (Consent::Selected, true) => Consent::Approved,
            _ => Consent::Off,
        };
    }

    pub(super) fn can_submit(&self) -> bool {
        let n = self.selected().count();
        n > 0 && n <= self.remaining && self.selected().all(|p| p.consent == Consent::Approved)
    }

    pub(super) fn take_confirmed(&mut self, prefs: &Settings) -> Result<Vec<u64>> {
        ensure!(
            self.can_submit(),
            "尚未逐项授权 / Individual consent required"
        );
        let mut ids = Vec::new();
        for row in self.selected() {
            let current = prefs
                .providers
                .iter()
                .find(|p| p.tool == self.tool && p.id == row.id);
            ensure!(
                current
                    .is_some_and(|p| p.name == row.name && check(prefs, p, self.lang) == row.stamp),
                "供应商或密钥已变化，请重新确认 / Provider or key changed; confirm again"
            );
            ids.push(row.id);
        }
        self.rows.clear();
        Ok(ids)
    }
}

impl Workspace {
    fn toggle_provider_grant(&mut self, index: usize, grant: bool, cx: &mut Context<Self>) {
        if let Some(picker) = self
            .plugins
            .popup
            .as_mut()
            .and_then(|p| p.providers.as_mut())
        {
            picker.toggle(index, grant);
            cx.notify();
        }
    }

    fn provider_choice(&self, picker: &Picker, index: usize, p: Theme, cx: &Context<Self>) -> Div {
        let item = &picker.rows[index];
        let selected = item.consent != Consent::Off;
        let approved = item.consent == Consent::Approved;
        let reason = picker.blocked(item);
        let heading = format!("{}   #{}", item.name, item.id);
        let choose = row()
            .id(("pick-provider", index))
            .flex_1()
            .min_w_0()
            .gap(px(9.))
            .p(px(8.))
            .rounded(px(6.))
            .when(reason.is_none(), |d| {
                d.cursor_pointer()
                    .hover(move |d| d.bg(rgb(p.hover)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.toggle_provider_grant(index, false, cx);
                    }))
            })
            .child(
                row()
                    .flex_none()
                    .size(px(16.))
                    .justify_center()
                    .border_1()
                    .rounded(px(4.))
                    .border_color(rgb(if selected { p.primary } else { p.muted }))
                    .when(selected, |d| {
                        d.bg(rgb(p.primary)).child(icon(CHECK, 12., p.on_primary))
                    }),
            )
            .child(
                text(
                    &heading,
                    13.,
                    if reason.is_none() { p.text } else { p.muted },
                )
                .flex_1()
                .min_w_0()
                .truncate(),
            )
            .tooltip(p.tip(heading));
        row()
            .flex_none()
            .gap(px(5.))
            .pr(px(8.))
            .min_h(px(42.))
            .rounded(px(7.))
            .when(selected, |d| d.bg(rgb(p.active)))
            .child(choose)
            .when_some(reason, |d, reason| d.child(text(reason, 12., p.muted)))
            .when(!selected && reason.is_none(), |d| {
                d.child(text(self.t("可导入", "Available"), 12., p.sub))
            })
            .when(selected, |d| {
                d.child(
                    p.button(("grant-provider", index), "")
                        .child(text(
                            if approved {
                                self.t("已授权 · 撤回", "Approved · Undo")
                            } else {
                                self.t("允许复制密钥", "Allow key copy")
                            },
                            12.,
                            if approved { p.green } else { p.accent },
                        ))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.toggle_provider_grant(index, true, cx);
                        })),
                )
            })
    }

    pub(super) fn provider_picker(
        &self,
        prompt: &Popup,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Div {
        let Some(picker) = &prompt.providers else {
            return div();
        };
        let n = picker.selected().count();
        let granted = picker
            .selected()
            .filter(|v| v.consent == Consent::Approved)
            .count();
        let free = picker.remaining;
        let enabled = picker.can_submit();
        let (title, capacity, count, submit) = if self.lang() == Language::Chinese {
            (
                format!("导入 {} 供应商", picker.tool.label()),
                format!("Core 剩余 {free} / {PROFILE_LIMIT}"),
                format!("已授权 {granted} / 已选 {n}"),
                format!("确认并导入 {n} 项"),
            )
        } else {
            (
                format!("Import {} providers", picker.tool.label()),
                format!("Core: {free} / {PROFILE_LIMIT} free"),
                format!("{granted} approved · {n} selected"),
                format!("Confirm and import {n}"),
            )
        };
        let explanation = self.t(
            "逐项授权后，将所选配置和各自的当前密钥持久保存到已核验的本机 Core。已授权设备可能读取密钥。只新建配置，不更改项目绑定。",
            "Approve each provider separately. Its settings and active key will be saved in a new profile on the verified local Core. Paired devices may read keys. Project bindings will not change."
        );
        let actions = row()
            .flex_none()
            .gap(px(8.))
            .flex_wrap()
            .justify_end()
            .child(text(count, 12., p.sub).flex_grow(1.))
            .child(
                p.button("import-cancel", self.t("取消", "Cancel"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.pick_plugin_row(0, cx);
                    })),
            )
            .child(
                p.primary("import-selected")
                    .child(submit)
                    .when(!enabled, |d| d.opacity(0.44).cursor_default())
                    .when(enabled, |d| {
                        d.on_click(cx.listener(|ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.pick_plugin_row(1, cx);
                        }))
                    }),
            );
        let modal = p
            .floating_menu("provider-consent")
            .w((size.width - px(36.)).min(px(590.)))
            .max_h(size.height - px(24.))
            .rounded(px(14.))
            .p(px(18.))
            .gap(px(12.))
            .child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .gap(px(8.))
                    .justify_between()
                    .child(text(title, 16., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(p.badge(capacity)),
            )
            .child(
                text(format!("{} · {explanation}", prompt.owner.0), 12.5, p.sub)
                    .flex_none()
                    .whitespace_normal()
                    .line_height(px(19.)),
            )
            .child(
                col()
                    .id("local-provider-list")
                    .min_h_0()
                    .max_h(px(365.))
                    .gap(px(4.))
                    .pr(px(8.))
                    .track_scroll(&prompt.scroll)
                    .overflow_y_scroll()
                    .when(picker.rows.is_empty(), |d| {
                        d.child(
                            text(
                                self.t(
                                    "暂无此类型的本地供应商",
                                    "No local providers for this tool",
                                ),
                                13.,
                                p.muted,
                            )
                            .p(px(14.)),
                        )
                    })
                    .children(
                        (0..picker.rows.len()).map(|i| self.provider_choice(picker, i, p, cx)),
                    ),
            )
            .child(scroll_hint(&prompt.scroll, p))
            .child(actions)
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                cx.stop_propagation();
                ui.pick_plugin_row(0, cx);
            }));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000080))
            .child(modal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Managed, ProviderKey};

    fn settings() -> Settings {
        let mut prefs = Settings::default();
        prefs.providers = (1..=4)
            .map(|id| {
                let tool = if id == 4 { Tool::Claude } else { Tool::Codex };
                let mut managed = Managed::new(tool);
                managed.base_url = "https://example.invalid/v1".into();
                managed.model = "test-model".into();
                // Deliberately not decryptable. Listing and selection must still work.
                managed.keys.push(ProviderKey::first(vec![1, 2, 3]));
                Provider {
                    id,
                    name: format!("Test {id}"),
                    tool,
                    managed: Some(managed),
                    target: String::new(),
                }
            })
            .collect();
        prefs
    }

    #[test]
    fn each_selected_provider_needs_its_own_revocable_consent() -> Result<()> {
        let mut prefs = settings();
        let mut picker = Picker::new(&prefs, Tool::Codex, &[], Language::Chinese);
        assert_eq!(picker.rows.len(), 3);
        assert!(!picker.can_submit());
        picker.toggle(0, false);
        picker.toggle(1, false);
        picker.toggle(0, true);
        assert!(!picker.can_submit());
        assert!(picker.take_confirmed(&prefs).is_err());
        picker.toggle(1, true);
        assert!(picker.can_submit());
        picker.toggle(1, false);
        picker.toggle(1, false);
        assert!(!picker.can_submit());
        picker.toggle(1, true);
        let keys = &mut prefs.providers[1].managed.as_mut().unwrap().keys;
        keys[0] = ProviderKey::first(vec![4, 5, 6]);
        assert!(picker.take_confirmed(&prefs).is_err());
        picker.toggle(1, false);
        assert_eq!(picker.take_confirmed(&prefs)?, vec![1]);
        assert!(!picker.can_submit());
        Ok(())
    }

    #[test]
    fn import_selection_is_not_tied_to_local_project_or_default_provider() -> Result<()> {
        let mut prefs = settings();
        assert!(prefs.set_default_provider(Tool::Codex, Some(1)));
        assert!(prefs.set_provider_enabled(2, false));
        let mut picker = Picker::new(&prefs, Tool::Codex, &[], Language::English);
        picker.toggle(1, false);
        assert_eq!(picker.selected().count(), 0);
        picker.toggle(2, false);
        picker.toggle(2, true);
        let ids = picker.take_confirmed(&prefs)?;
        assert_eq!(ids, vec![3]);
        assert_eq!(prefs.default_provider(Tool::Codex), Some(1));
        assert!(Import::capture_selected(&prefs, Tool::Codex, 2).is_err());
        assert!(Import::capture_selected(&prefs, Tool::Claude, 3).is_err());
        assert_eq!(
            Import::capture_selected(&prefs, Tool::Codex, 3)?.provider_id(),
            3
        );
        Ok(())
    }

    #[test]
    fn provider_association_shares_only_the_selected_tool_and_resolves_again() -> Result<()> {
        use crate::plugins::exchange::Exchange;
        let mut prefs = settings();
        prefs.projects = vec![serde_json::from_value(
            serde_json::json!({"id":14,"name":"sample","path":"private","claude":4}),
        )?];
        assert!(prefs.set_default_provider(Tool::Codex, Some(1)));
        let capture = |s: &Settings| Exchange::capture(s, Some(14), Some("workspace.route.codex"));
        assert_eq!(
            capture(&prefs).projects,
            Some(serde_json::json!([{"id":14,"codex":{"id":1,"name":"Test 1"}}]))
        );
        assert!(prefs.bind(14, Tool::Codex, Some(3)));
        assert_eq!(
            capture(&prefs).projects,
            Some(serde_json::json!([{"id":14,"codex":{"id":3,"name":"Test 3"}}]))
        );
        assert_eq!(
            Exchange::capture(&prefs, Some(14), None).routes,
            Some([Some(3), Some(4)])
        );
        Ok(())
    }

    #[test]
    fn skip_duplicate_names_unavailable_and_full_profiles() {
        let mut prefs = settings();
        let names = vec![profile_name("Test 1"); PROFILE_LIMIT - 1];
        let mut picker = Picker::new(&prefs, Tool::Codex, &names, Language::English);
        picker.toggle(0, false);
        assert_eq!(picker.selected().count(), 0);
        picker.toggle(1, false);
        picker.toggle(2, false);
        assert_eq!(picker.selected().count(), 1);
        prefs.providers[0].name = "Test 2".into();
        prefs.providers[2].managed = None;
        let mut picker = Picker::new(&prefs, Tool::Codex, &[], Language::English);
        picker.toggle(0, false);
        picker.toggle(1, false);
        picker.toggle(2, false);
        assert_eq!(picker.selected().count(), 1);
        assert!(picker.blocked(&picker.rows[1]).is_some());
        assert!(picker.blocked(&picker.rows[2]).is_some());
        let mut picker = Picker::new(
            &prefs,
            Tool::Claude,
            &vec![String::new(); PROFILE_LIMIT],
            Language::Chinese,
        );
        picker.toggle(0, false);
        assert_eq!(picker.selected().count(), 0);
    }
}
