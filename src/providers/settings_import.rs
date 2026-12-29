use super::{Tool, Workspace, access::Dialog};
use crate::{provider::cc_import, style::*};
use gpui::{Context, Div, PathPromptOptions, div, prelude::*, px, rgb};
use std::{collections::BTreeSet, path::PathBuf};

pub(super) struct Import {
    path: PathBuf,
    preview: cc_import::Preview,
    selected: BTreeSet<usize>,
    keys: bool,
    http: bool,
}

impl Workspace {
    pub(super) fn pick_cc_switch(&mut self, cx: &mut Context<Self>) {
        if self.picking || self.catalog.access.busy() || !self.provider_writable(cx) {
            return;
        }
        if self
            .catalog
            .common
            .as_ref()
            .is_some_and(|d| d.dirty() || d.pending.is_some())
        {
            self.show(
                self.t(
                    "请先保存或放弃通用配置更改",
                    "Save or discard common edits first.",
                ),
                cx,
            );
            return;
        }
        let tool = self.provider_tool;
        let epoch = self.catalog.access.epoch;
        self.picking = true;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.t("选择 cc-switch.db", "Choose cc-switch.db").into()),
        });
        cx.spawn(async move |view, cx| {
            let result = paths.await;
            let _ = view.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if !ui.in_catalog() || ui.provider_tool != tool || ui.catalog.access.epoch != epoch
                {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) if paths.len() == 1 => {
                        ui.preview_import(paths[0].clone(), cx)
                    }
                    Ok(Ok(_)) => {}
                    _ => ui.show(ui.t("打开文件选择器失败", "File picker unavailable"), cx),
                }
            });
        })
        .detach();
    }

    fn preview_import(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let prefs = self.prefs.clone();
        let epoch = self.begin_access(Dialog::Read, cx);
        cx.spawn(async move |view, cx| {
            let (path, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = cc_import::inspect(&path, &prefs);
                    (path, result)
                })
                .await;
            let _ = view.update(cx, |ui, cx| {
                if !ui.in_catalog() || epoch != ui.catalog.access.epoch {
                    return;
                }
                ui.catalog.access.dialog = Some(match result {
                    Err(e) => Dialog::Failed(e),
                    Ok(preview) => Dialog::Import(Import {
                        path,
                        preview,
                        selected: Default::default(),
                        keys: false,
                        http: false,
                    }),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn confirm_import(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let Some(Dialog::Import(data)) = &self.catalog.access.dialog else {
            return;
        };
        let selected: Vec<_> = data.selected.iter().copied().collect();
        if selected.is_empty()
            || (!data.http && selected.iter().any(|&i| data.preview.items[i].http))
        {
            return;
        }
        let include_keys = data.keys;
        let preview = data.preview.clone();
        let rev = self.workspace_revision();
        let count = self.prefs.providers.len();
        let mut prefs = self.prefs.clone();
        let epoch = self.begin_access(Dialog::Importing, cx);
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    cc_import::apply(&preview, &selected, include_keys, &mut prefs).map(|()| prefs)
                })
                .await;
            let _ = view.update(cx, |ui, cx| {
                if epoch != ui.catalog.access.epoch {
                    return;
                }
                cx.notify();
                let next = match result {
                    Err(e) => {
                        ui.catalog.access.dialog = Some(Dialog::Failed(e));
                        return;
                    }
                    Ok(next) => next,
                };
                if rev != ui.workspace_revision()
                    || !ui.workspace_writable()
                    || ui.prefs.providers.len() != count
                    || ui
                        .prefs
                        .next_id()
                        .checked_add((next.providers.len() - count) as u64)
                        != Some(next.next_id())
                {
                    ui.catalog.access.dialog = Some(Dialog::Failed(
                        ui.t(
                            "工作区已变化，请重新预览",
                            "Workspace changed. Preview again.",
                        )
                        .into(),
                    ));
                    return;
                }
                // 只取导入增量。后台检查期间界面布局等其他状态可能改变。
                let mut common = Vec::new();
                for tool in [Tool::Codex, Tool::Claude] {
                    if ui.prefs.common(tool).is_empty() && !next.common(tool).is_empty() {
                        common.push(tool);
                        ui.prefs.assign_common(tool, next.common(tool).to_owned());
                    }
                }
                let mut ids = Vec::new();
                for item in &next.providers[count..] {
                    let id = ui.prefs.allocate();
                    ids.push(id);
                    ui.prefs.providers.push(item.clone());
                    ui.prefs.set_provider_enabled(id, next.provider_enabled(id));
                }
                let n = ids.len() + common.len();
                ui.catalog.access.dialog = Some(Dialog::SavingImport { ids, common });
                ui.save_provider_change(
                    format!(
                        "{} · {n}",
                        ui.t(
                            "已导入，未更改项目绑定或全局配置",
                            "Imported. Bindings and global settings unchanged"
                        )
                    ),
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn finish_import(&mut self, ok: bool) {
        if !matches!(
            self.catalog.access.dialog,
            Some(Dialog::SavingImport { .. })
        ) {
            return;
        }
        let Some(Dialog::SavingImport { ids, common }) = self.catalog.access.dialog.take() else {
            return;
        };
        if ok {
            self.catalog.search = Default::default();
            self.catalog.reset_results();
            self.catalog.common = None;
        } else {
            for id in ids {
                self.prefs.remove_provider(id);
            }
            for tool in common {
                self.prefs.assign_common(tool, String::new());
            }
            self.catalog.access.dialog = Some(Dialog::Failed(
                self.t(
                    "导入未保存，请检查工作区后重试",
                    "Import not saved. Check workspace storage and retry.",
                )
                .into(),
            ));
        }
    }

    pub(super) fn import_content(&self, data: &Import, p: Theme, cx: &Context<Self>) -> Div {
        let path = data.path.clone();
        let count = data.selected.len();
        let http = data.selected.iter().any(|&i| data.preview.items[i].http);
        let can_import = count > 0 && (!http || data.http);
        let title = format!("{} · {count}", self.t("导入所选", "Import selected"));
        let list = col()
            .min_h_0()
            .max_h(px(290.))
            .id("import-items")
            .overflow_y_scroll()
            .gap(px(4.))
            .children(data.preview.items.iter().enumerate().map(|(index, item)| {
                let selected = data.selected.contains(&index);
                let label = if item.common {
                    self.t("仅填入空白配置", "Empty settings only").into()
                } else {
                    format!(
                        "{}  ·  {} {}",
                        item.endpoint,
                        item.keys,
                        self.t("把密钥", "keys")
                    )
                };
                row()
                    .id(("cc-option", index))
                    .flex_none()
                    .cursor_pointer()
                    .rounded_md()
                    .gap(px(10.))
                    .p(px(8.))
                    .bg(rgb(if selected { p.active } else { p.rail }))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(
                        div()
                            .size(px(17.))
                            .border_1()
                            .rounded_sm()
                            .border_color(rgb(if selected { p.accent } else { p.muted }))
                            .when(selected, |el| el.child(icon(CHECK, 15., p.accent))),
                    )
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .child(text(&item.name, 14., p.text).truncate())
                            .child(
                                text(label.clone(), 12., if item.http { p.red } else { p.sub })
                                    .truncate()
                                    .id(("cc-endpoint", index))
                                    .tooltip(p.tip(label)),
                            ),
                    )
                    .child(p.badge(item.tool.label()))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(Dialog::Import(d)) = &mut ui.catalog.access.dialog {
                            if !d.selected.remove(&index) {
                                d.selected.insert(index);
                            }
                            d.http = false;
                            cx.notify();
                        }
                    }))
            }));
        let toggle = |is_http: bool, on: bool, label: &'static str| {
            row()
                .gap(px(8.))
                .child(
                    self.switch_view(if is_http { "cc-http" } else { "cc-keys" }, on, p)
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(Dialog::Import(d)) = &mut ui.catalog.access.dialog {
                                if is_http {
                                    d.http = !d.http;
                                } else {
                                    d.keys = !d.keys;
                                    d.http = false;
                                }
                                cx.notify();
                            }
                        })),
                )
                .child(text(label, 12., if is_http { p.red } else { p.sub }))
        };
        col().min_h_0().gap(px(10.))
            .child(row().gap(px(8.)).flex_none()
                .child(text(path.display().to_string(),12.,p.sub).min_w_0().flex_1().truncate().id("cc-path").tooltip(p.tip(path.display().to_string())))
                .child(p.button("pick-again",self.t("选择文件","Choose file")).on_click(cx.listener(|ui,_,_,cx|ui.pick_cc_switch(cx))))
                .child(p.icon_button("refresh-import",REFRESH).tooltip(p.tip(self.t("重新预览","Reload preview")))
                    .on_click(cx.listener(move|ui,_,_,cx|ui.preview_import(path.clone(),cx)))))
            .child(text(self.t("仅从可信数据库导入。配置可能包含命令。不会覆盖已有项、绑定项目或写全局文件。","Use a trusted database. Settings may include commands. No overwrites, project bindings or global writes."),13.,p.sub))
            .child(text(format!("{} {} · {} {}",data.preview.items.len(),self.t("项可选","available"),data.preview.skipped,self.t("项已跳过（同名、无效或不支持）","skipped (duplicate, invalid or unsupported)")),12.,p.muted))
            .child(list)
            .child(toggle(false,data.keys,self.t("同时导入所选供应商的密钥（本机加密）","Include keys for selected providers (encrypted locally)")))
            .when(http,|el|el.child(toggle(true,data.http,self.t("允许所选 HTTP 地址明文传输密钥和对话","Allow plaintext keys and chats over selected HTTP connections"))))
            .child(row().flex_none().gap(px(10.)).justify_end().child(self.cancel_access(p,cx))
                .child(p.primary("confirm-cc").child(title)
                    .when(!can_import,|el|el.opacity(0.5).cursor_default())
                    .when(can_import,|el|el.on_click(cx.listener(|ui,_,_,cx|ui.confirm_import(cx))))))
    }
}
