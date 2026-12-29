use super::{Catalog, Details, Layer, Provider, Tool, Workspace, details::card};
use crate::{
    editor::provider::code::{Code, Slot},
    provider::KeyChange,
    style::*,
};
use gpui::{Div, Keystroke, div, prelude::*, px, rgb};
use serde_json::Value;

#[derive(Clone, Copy)]
pub(super) enum Leave {
    Close,
    Tab(Details),
    Switch(bool),
}
pub(super) struct Document {
    auth: bool,
    pub code: Code,
    leave: Option<Leave>,
    pending: Option<Provider>,
    validation: std::cell::RefCell<Option<(String, Option<String>)>>,
}
impl Document {
    pub fn editable(&self) -> bool {
        self.leave.is_none() && self.pending.is_none()
    }
}
impl Catalog {
    pub(crate) fn take_detail(&mut self) -> (Option<(u64, Details)>, Layer) {
        (self.detail.take(), self.layer)
    }
    pub(crate) fn restore_detail(&mut self, state: (Option<(u64, Details)>, Layer)) {
        (self.detail, self.layer) = state;
    }
    pub(crate) fn code(&self, slot: Slot) -> Option<&Code> {
        match slot {
            Slot::Common => Some(&self.common.as_ref()?.code),
            Slot::Full => Some(&self.document.as_ref()?.code),
            _ => None,
        }
    }
    pub(crate) fn code_mut(&mut self, slot: Slot) -> Option<&mut Code> {
        match slot {
            Slot::Common => Some(&mut self.common.as_mut()?.code),
            Slot::Full => Some(&mut self.document.as_mut().filter(|d| d.editable())?.code),
            _ => None,
        }
    }
}

impl Workspace {
    pub(super) fn load_document(&mut self, auth: bool) {
        let Some((id, Details::Full)) = self.catalog.detail else {
            return;
        };
        let Some(item) = self.prefs.providers.iter().find(|p| p.id == id) else {
            return;
        };
        let Some(m) = &item.managed else { return };
        let raw = m.source(item.tool, self.prefs.common(item.tool), auth);
        self.preedit.clear();
        self.cursor = None;
        self.catalog.document = Some(Document {
            auth,
            code: Code::new(&raw),
            leave: None,
            pending: None,
            validation: Default::default(),
        });
    }
    pub(super) fn leave_document(&mut self, action: Leave, cx: &mut Context<Self>) -> bool {
        if let Some(d) = &mut self.catalog.document {
            if d.pending.is_some() {
                return false;
            }
            if d.code.buffer.dirty() || !self.preedit.is_empty() {
                d.leave = Some(action);
                self.preedit.clear();
                cx.notify();
                return false;
            }
        }
        true
    }
    pub(super) fn close_details(&mut self, cx: &mut Context<Self>) {
        if self.leave_document(Leave::Close, cx) {
            self.reset_input();
            cx.notify();
        }
    }
    fn discard_document(&mut self, discard: bool, cx: &mut Context<Self>) {
        let Some((id, _)) = self.catalog.detail else {
            return;
        };
        let Some(action) = self.catalog.document.as_mut().and_then(|d| d.leave.take()) else {
            return;
        };
        if discard {
            self.catalog.document = None;
            match action {
                Leave::Close => self.reset_input(),
                Leave::Tab(tab) => self.choose_detail(id, tab, cx),
                Leave::Switch(auth) => self.load_document(auth),
            }
        }
        cx.notify();
    }
    fn patch_document(&self, item: &Provider, d: &Document) -> Result<Provider, String> {
        let mut next = item.clone();
        let m = item.managed.as_ref().ok_or("Missing provider")?;
        next.managed =
            Some(m.edit_document(item.tool, item.id, &self.prefs, d.auth, d.code.raw())?);
        Ok(next)
    }
    fn save_document(&mut self, cx: &mut Context<Self>) {
        if !self.preedit.is_empty() {
            return;
        }
        let Some((id, Details::Full)) = self.catalog.detail else {
            return;
        };
        let Some(d) = &self.catalog.document else {
            return;
        };
        if !d.editable() || !d.code.buffer.dirty() || d.code.error {
            return;
        }
        let Some(item) = self.prefs.providers.iter().find(|i| i.id == id) else {
            return;
        };
        let Ok(next) = self.patch_document(item, d) else {
            return;
        };
        let common = self.prefs.common(item.tool).to_owned();
        let before = item.clone();
        match self.store_managed(next, common, KeyChange::Keep, cx) {
            Ok(()) => {
                if let Some(d) = &mut self.catalog.document {
                    d.pending = Some(before);
                }
            }
            Err(error) => self.show(error, cx),
        }
        cx.notify();
    }
    pub(crate) fn finish_document_save(&mut self, ok: bool) {
        self.finish_common_save(ok);
        self.finish_import(ok);
        let Some(d) = &mut self.catalog.document else {
            return;
        };
        let Some(before) = d.pending.take() else {
            return;
        };
        if !ok {
            if let Some(item) = self.prefs.providers.iter_mut().find(|p| p.id == before.id) {
                *item = before;
            }
        } else if d.auth || d.code.raw().trim().is_empty() {
            let auth = d.auth;
            self.load_document(auth);
        } else {
            d.code.buffer.mark_saved();
        }
    }
    pub(super) fn document_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(d) = &mut self.catalog.document else {
            return false;
        };
        let name = key.key.as_str();
        if d.leave.is_some() {
            if matches!(name, "enter" | "escape") {
                self.discard_document(name == "enter", cx)
            }
            return true;
        }
        if d.pending.is_some() {
            return true;
        }
        match name {
            "escape" => self.close_details(cx),
            "s" if key.modifiers.control => self.save_document(cx),
            "tab" if !key.modifiers.control => {
                d.code.insert("    ");
                cx.notify();
            }
            _ => return d.code.key(key, cx) || key.modifiers.control || key.modifiers.alt,
        }
        true
    }
    pub(super) fn document_panel(&self, item: &Provider, p: Theme, cx: &Context<Self>) -> Div {
        let Some(d) = &self.catalog.document else {
            return card(p);
        };
        let dirty = d.code.buffer.dirty();
        let error = if dirty {
            // 滚动和光标闪烁时不重复解析大型 MCP 文档。保存仍以当时的供应商和通用配置重新校验。
            let mut last = d.validation.borrow_mut();
            if last.as_ref().is_none_or(|(raw, _)| raw != d.code.raw()) {
                *last = Some((d.code.raw().to_owned(), self.patch_document(item, d).err()));
            }
            last.as_ref().and_then(|(_, error)| error.clone())
        } else {
            None
        };
        let ready = dirty && error.is_none() && d.editable() && !d.code.error;
        let tabs = if item.tool == Tool::Codex {
            vec![("auth.json", true), ("config.toml", false)]
        } else {
            vec![("settings.json", false)]
        };
        let actions = row()
            .gap(px(8.))
            .children(tabs.into_iter().map(|(name, auth)| {
                p.button(name, name)
                    .when(auth == d.auth, |el| {
                        el.bg(rgb(p.active))
                            .text_color(rgb(p.accent))
                            .border_color(rgb(p.accent))
                    })
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if ui.catalog.document.as_ref().is_some_and(|d| d.auth != auth)
                            && ui.leave_document(Leave::Switch(auth), cx)
                        {
                            ui.load_document(auth);
                            cx.notify();
                        }
                    }))
            }))
            .child(div().flex_1())
            .when(dirty, |el| el.child(p.badge(self.t("未保存", "Unsaved"))))
            .child(
                p.primary("save-full")
                    .px(px(16.))
                    .h(px(34.))
                    .child(if d.pending.is_some() {
                        self.t("保存中…", "Saving…")
                    } else {
                        self.t("保存", "Save")
                    })
                    .when(!ready, |el| el.opacity(0.45).cursor_default())
                    .when(ready, |el| {
                        el.on_click(cx.listener(|ui, _, _, cx| ui.save_document(cx)))
                    }),
            );
        let note = if d.auth {
            self.t(
                "密钥由 API 密钥页管理。仅支持 apikey 模式，*** 为受保护的占位符。",
                "Keys are managed under API keys. Only apikey mode is supported. Keep *** unchanged.",
            )
        } else {
            self.t(
                "只保存到当前供应商。仅粘贴可信配置，CLI 可能执行 MCP 或 Hook 命令。地址和密钥请单独编辑。",
                "Saved to this provider only. Use trusted settings: the CLI can run MCP or hook commands. Edit endpoints and keys separately.",
            )
        };
        card(p)
            .child(actions)
            .child(text(note, 13., p.sub))
            .when(d.leave.is_some(), |el| {
                el.child(
                    row()
                        .gap(px(10.))
                        .child(text(
                            self.t("放弃未保存的更改？", "Discard unsaved changes?"),
                            14.,
                            p.accent,
                        ))
                        .child(div().flex_1())
                        .child(
                            p.button("keep-full", self.t("继续编辑", "Keep editing"))
                                .on_click(
                                    cx.listener(|ui, _, _, cx| ui.discard_document(false, cx)),
                                ),
                        )
                        .child(
                            p.button("discard-full", self.t("放弃", "Discard"))
                                .text_color(rgb(p.red))
                                .on_click(
                                    cx.listener(|ui, _, _, cx| ui.discard_document(true, cx)),
                                ),
                        ),
                )
            })
            .child(self.code_box(Slot::Full, &d.code, d.editable(), 432., p, cx))
            .when_some(error, |el, e| el.child(text(e, 13., p.red)))
            .child(text(
                format!(
                    "Ln {}   ·   Ctrl+S   ·   Ctrl+Z / Ctrl+Y",
                    d.code.buffer.row() + 1
                ),
                12.,
                p.muted,
            ))
    }
}

pub(super) struct Diff {
    path: String,
    missing: bool,
    fields: Vec<(String, bool)>,
}
fn compare(path: &str, live: &Value, desired: &Value, fields: &mut Vec<(String, bool)>) {
    if let Some(map) = desired.as_object() {
        for (key, value) in map {
            let label = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            compare(&label, &live[key], value, fields);
        }
    } else {
        fields.push((path.into(), live == desired));
    }
}
impl Workspace {
    pub(crate) fn resume_preview(&mut self, cx: &mut Context<Self>) {
        if self.catalog.layer == Layer::Live {
            self.refresh_live(cx)
        }
    }
    pub(super) fn refresh_live(&mut self, cx: &mut Context<Self>) {
        let Some((id, Details::Preview)) = self.catalog.detail else {
            return;
        };
        let Some(item) = self.prefs.providers.iter().find(|i| i.id == id) else {
            return;
        };
        let Ok(desired) = item.preview(&self.prefs) else {
            return;
        };
        let tool = item.tool;
        let parent = self.prefs.session_sources.home(tool).map(ToOwned::to_owned);
        self.catalog.home_epoch += 1;
        let epoch = self.catalog.home_epoch;
        self.catalog.live = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let diff = cx
                .background_executor()
                .spawn(async move {
                    let path = crate::model::cli_home::config_dir(tool, parent.as_deref())
                        .ok_or(())?
                        .join(if tool == Tool::Codex {
                            "config.toml"
                        } else {
                            "settings.json"
                        });
                    let raw = match crate::wsl::unc(&path) {
                        Some((_, file)) => crate::wsl::Place::of(&path)
                            .ok_or(())?
                            .read(&file, 512 * 1024)
                            .map_err(|_| ())?,
                        None => crate::provider::read_native(&path).map_err(|_| ())?,
                    };
                    let raw = raw.map(zeroize::Zeroizing::new);
                    let parse = |s: &str| -> Result<Value, ()> {
                        if tool == Tool::Codex {
                            toml::from_str(s).map_err(|_| ())
                        } else {
                            serde_json::from_str(s).map_err(|_| ())
                        }
                    };
                    let live = match &raw {
                        Some(bytes) => parse(
                            std::str::from_utf8(bytes)
                                .map_err(|_| ())?
                                .trim_start_matches('\u{feff}'),
                        )?,
                        None => Value::Null,
                    };
                    if raw.is_some() && !live.is_object() {
                        return Err(());
                    }
                    let mut fields = Vec::new();
                    compare("", &live, &parse(&desired)?, &mut fields);
                    Ok(Diff {
                        path: path.display().to_string(),
                        missing: raw.is_none(),
                        fields,
                    })
                })
                .await;
            let _ = view.update(cx, |ui, cx| {
                if ui.catalog.home_epoch == epoch
                    && ui.catalog.detail == Some((id, Details::Preview))
                    && ui.catalog.layer == Layer::Live
                {
                    ui.catalog.live = Some(diff);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn live_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let panel = col().gap(px(8.)).child(
            row().child(div().flex_1()).child(
                p.button("live-refresh", self.t("刷新", "Refresh"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.refresh_live(cx))),
            ),
        );
        match &self.catalog.live {
            None => panel.child(text(self.t("正在读取…", "Reading…"), 13., p.sub)),
            Some(Err(_)) => panel.child(text(
                self.t(
                    "无法安全读取或解析本机配置，请检查 CLI Home。",
                    "Cannot safely read or parse the local config. Check CLI Home.",
                ),
                13.,
                p.red,
            )),
            Some(Ok(diff)) => {
                let same = self.t("一致", "Unchanged");
                let label = if diff.missing {
                    self.t("文件不存在", "File missing")
                } else if diff.fields.iter().all(|(_, v)| *v) {
                    same
                } else {
                    self.t("有差异", "Different")
                };
                panel
                    .child(
                        row()
                            .gap(px(10.))
                            .child(p.badge(label))
                            .child(text(&diff.path, 13., p.text)),
                    )
                    .children(diff.fields.iter().map(|(field, equal)| {
                        row()
                            .px(px(10.))
                            .h(px(30.))
                            .rounded_md()
                            .bg(rgb(p.bg))
                            .child(text(field, 13., p.text).flex_1().min_w_0().truncate())
                            .child(text(
                                if *equal {
                                    same
                                } else {
                                    self.t("会话覆盖", "Session override")
                                },
                                12.,
                                if *equal { p.green } else { p.accent },
                            ))
                    }))
            }
        }
    }
}

#[test]
fn comparison_only_reports_owned_paths_and_never_includes_local_values() {
    let live =
        serde_json::json!({"model":"different","env":{"AUTH_TOKEN":"private","mode":"same"}});
    let target = serde_json::json!({"model":"configured","env":{"mode":"same","extra":"new"}});
    let mut fields = Vec::new();
    compare("", &live, &target, &mut fields);
    assert_eq!(fields.len(), 3);
    assert!(fields.contains(&("env.mode".into(), true)));
    assert!(fields.contains(&("model".into(), false)));
    assert!(fields.contains(&("env.extra".into(), false)));
}
