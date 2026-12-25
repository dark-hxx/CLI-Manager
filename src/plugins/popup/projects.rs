//! Project selection lives in the host consent dialog. Neither the search
//! query nor data for unselected projects crosses the plugin boundary.
use super::{Pick, Popup, Workspace};
use crate::{
    find::Line,
    plugins::exchange::{ProjectChoice, SyncScope},
    style::*,
};
use gpui::{Context, Div, Pixels, Size, div, prelude::*, px, rgb, rgba};
use std::{path::Path, sync::Arc};

#[derive(Clone, Copy)]
enum Selection {
    Toggle(usize),
    Matches,
    Invert,
    Clear,
}

fn select(choices: &mut [ProjectChoice], filter: &str, action: Selection) {
    for (index, c) in choices.iter_mut().enumerate() {
        if c.available != Some(true) {
            continue;
        }
        if matches!(action, Selection::Clear) {
            c.selected = false;
        } else if c.search.contains(filter) {
            match action {
                Selection::Matches => c.selected = true,
                Selection::Invert => c.selected = !c.selected,
                Selection::Toggle(i) if i == index => c.selected = !c.selected,
                _ => {}
            }
        }
    }
}

fn local_folder(path: &str) -> bool {
    let p = Path::new(path);
    !path.starts_with("//") && !path.starts_with("\\\\") && p.is_absolute() && p.is_dir()
}

impl Popup {
    fn project_scope(&self) -> Option<&SyncScope> {
        match &self.rows.get(1)?.pick {
            Pick::Submit { scope, .. } => scope.as_ref(),
            _ => None,
        }
    }

    fn project_scope_mut(&mut self) -> Option<&mut SyncScope> {
        match &mut self.rows.get_mut(1)?.pick {
            Pick::Submit { scope, .. } => scope.as_mut(),
            _ => None,
        }
    }

    pub(super) fn is_project_picker(&self) -> bool {
        self.project_scope().is_some_and(|s| s.choices.is_some())
    }

    pub(super) fn can_submit_projects(&self) -> bool {
        self.project_scope().is_none_or(SyncScope::valid_selection)
    }

    pub(super) fn init_project_search(&mut self, cx: &mut Context<Workspace>) {
        let Some(scope) = self.project_scope().filter(|s| s.choices.is_some()) else {
            return;
        };
        let rows = scope.rows.clone();
        self.live.editor = Some((0, Line::default()));
        // Directory metadata can block on disconnected drives; don't do I/O
        // in the renderer. Only the exact dialog that started this may update.
        let lookup = cx.background_spawn(async move {
            let available = rows
                .iter()
                .map(|r| r["path"].as_str().is_some_and(local_folder))
                .collect::<Vec<_>>();
            (rows, available)
        });
        cx.spawn(async move |weak, cx| {
            let (rows, available) = lookup.await;
            let _ = weak.update(cx, |ui, cx| {
                if let Some(choices) = ui
                    .plugins
                    .popup
                    .as_mut()
                    .and_then(Popup::project_scope_mut)
                    .filter(|s| Arc::ptr_eq(&s.rows, &rows))
                    .and_then(|s| s.choices.as_mut())
                {
                    for (c, ok) in choices.iter_mut().zip(available) {
                        c.available = Some(ok);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn project_filter(&self) -> String {
        self.live
            .editor
            .as_ref()
            .map(|(_, line)| line.query.trim().to_lowercase())
            .unwrap_or_default()
    }
}

impl Workspace {
    fn select_projects(&mut self, action: Selection, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.plugins.popup {
            let filter = dialog.project_filter();
            if let Some(choices) = dialog.project_scope_mut().and_then(|s| s.choices.as_mut()) {
                select(choices, &filter, action);
                dialog.cursor = 0;
                cx.notify();
            }
        }
    }

    fn sync_project_row(
        &self,
        index: usize,
        c: &ProjectChoice,
        item: &serde_json::Value,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = item["name"]
            .as_str()
            .filter(|s| crate::plugins::contributions::label(s, 512))
            .unwrap_or("—");
        let path = item["path"].as_str().unwrap_or("—");
        let ready = c.available == Some(true);
        let (tag, color) = match c.available {
            None => (self.t("检查中", "Checking"), p.muted),
            Some(false) => (self.t("目录不可用", "Unavailable"), p.red),
            Some(true) if c.bound => (self.t("已绑定", "Bound"), p.green),
            Some(true) => (self.t("未绑定", "Not bound"), p.sub),
        };
        row()
            .id(("sync-project", index))
            .flex_none()
            .min_w_0()
            .px(px(10.))
            .py(px(7.))
            .gap(px(10.))
            .rounded(px(8.))
            .when(ready, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.select_projects(Selection::Toggle(index), cx);
                    }))
            })
            .when(c.selected, |d| d.bg(rgb(p.active)))
            .child(
                row()
                    .flex_none()
                    .size(px(16.))
                    .rounded(px(4.))
                    .justify_center()
                    .border_1()
                    .border_color(rgb(if ready { p.muted } else { p.line }))
                    .when(c.selected, |d| {
                        d.bg(rgb(p.primary))
                            .border_color(rgb(p.primary))
                            .child(icon(CHECK, 13., p.on_primary))
                    }),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(
                                text(name, 13., if ready { p.text } else { p.muted })
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(text(tag, 12., color).flex_none()),
                    )
                    .child(
                        text(path, 12., p.sub)
                            .line_height(px(17.))
                            .whitespace_normal(),
                    ),
            )
            .tooltip(p.tip(format!("{name}\n{path}")))
    }

    pub(super) fn project_picker(
        &self,
        prompt: &Popup,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let scope = prompt.project_scope()?;
        let choices = scope.choices.as_ref()?;
        let (_, line) = prompt.live.editor.as_ref()?;
        let filter = prompt.project_filter();
        let total = choices.len();
        let selected = choices.iter().filter(|c| c.selected).count();
        let valid = scope.valid_selection();
        let visible = choices
            .iter()
            .enumerate()
            .filter(|(_, c)| c.search.contains(&filter));
        let matches = visible.clone().count();
        let header = row()
            .flex_none()
            .gap(px(8.))
            .child(
                text(self.t("选择同步项目", "Select projects"), 16., p.text)
                    .font_weight(gpui::FontWeight::SEMIBOLD),
            )
            .child(row().flex_1())
            .child(text(
                format!("{} {selected} / {total}", self.t("已选", "Selected")),
                13.,
                p.accent,
            ));
        let search = row()
            .flex_none()
            .gap(px(6.))
            .child(self.line_field(line, self.t("搜索名称或目录", "Search name or path"), p, cx))
            .when(!line.query.is_empty(), |d| {
                d.child(
                    p.icon_button("clear-project-search", CROSS)
                        .on_click(cx.listener(|ui, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(dialog) =
                                ui.plugins.popup.as_mut().filter(|p| p.is_project_picker())
                            {
                                dialog.live.editor = Some((0, Line::default()));
                                ui.preedit.clear();
                                cx.notify();
                            }
                        })),
                )
            });
        let (all, invert) = if filter.is_empty() {
            (self.t("全选", "Select all"), self.t("反选", "Invert"))
        } else {
            (
                self.t("选中匹配项", "Select matches"),
                self.t("反选匹配项", "Invert matches"),
            )
        };
        let hidden = selected - visible.clone().filter(|(_, c)| c.selected).count();
        let tools = row()
            .flex_none()
            .gap(px(6.))
            .flex_wrap()
            .children(
                [
                    (all, Selection::Matches),
                    (invert, Selection::Invert),
                    (self.t("清空选择", "Clear all"), Selection::Clear),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (label, action))| {
                    p.button(("sync-project-selection", index), label)
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.select_projects(action, cx);
                        }))
                }),
            )
            .when(!filter.is_empty(), |d| {
                d.child(text(
                    if hidden > 0 {
                        format!(
                            "{matches} {} · {hidden} {}",
                            self.t("项匹配", "matches"),
                            self.t("项已选未显示", "selected hidden")
                        )
                    } else {
                        format!("{matches} {}", self.t("项匹配", "matches"))
                    },
                    12.,
                    if hidden > 0 { p.accent } else { p.sub },
                ))
            });
        let list = col()
            .id("sync-projects")
            .h((size.height - px(306.)).clamp(px(66.), px(362.)))
            .min_h_0()
            .gap(px(3.))
            .pr(px(9.))
            .track_scroll(&prompt.scroll)
            .overflow_y_scroll()
            .when(matches == 0, |d| {
                d.child(
                    text(
                        self.t("没有匹配的项目", "No matching projects"),
                        13.,
                        p.muted,
                    )
                    .p(px(16.)),
                )
            })
            .children(
                visible
                    .map(|(index, c)| self.sync_project_row(index, c, &scope.rows[index], p, cx)),
            );
        let footer = row()
            .flex_none()
            .justify_end()
            .gap(px(9.))
            .when(selected > 0 && !valid, |d| {
                d.child(
                    text(
                        self.t("请减少勾选数量", "Select fewer projects"),
                        12.,
                        p.red,
                    )
                    .flex_1()
                    .min_w_0(),
                )
            })
            .child(
                p.button("sync-project-cancel", self.t("取消", "Cancel"))
                    .when(prompt.cursor == 0, |d| d.border_color(rgb(p.accent)))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.pick_plugin_row(0, cx);
                    })),
            )
            .child(
                p.primary("sync-project-confirm")
                    .child(format!(
                        "{} ({selected})",
                        self.t("同步并绑定", "Sync and bind")
                    ))
                    .when(!valid, |d| d.opacity(0.45).cursor_default())
                    .when(prompt.cursor == 1, |d| {
                        d.border_1().border_color(rgb(p.text))
                    })
                    .when(valid, |d| {
                        d.on_click(cx.listener(|ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.pick_plugin_row(1, cx);
                        }))
                    }),
            );
        let dialog = p
            .floating_menu("sync-project-dialog")
            .w((size.width - px(32.)).min(px(620.)))
            .max_h(size.height - px(16.))
            .p(px(16.))
            .rounded(px(14.))
            .gap(px(10.))
            .child(header)
            .child(
                text(&prompt.subtitle, 12.5, p.sub)
                    .line_height(px(18.))
                    .whitespace_normal()
                    .flex_none(),
            )
            .child(search)
            .child(tools)
            .child(list)
            .child(scroll_hint(&prompt.scroll, p))
            .child(footer)
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                cx.stop_propagation();
                ui.pick_plugin_row(0, cx);
            }));
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000080))
                .child(dialog),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;
    use serde_json::json;

    #[test]
    fn batch_only_shares_chosen_project_rows() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut prefs = Settings::default();
        for (id, name) in [(1, "FarDock"), (2, "私人"), (3, "missing"), (4, "SSH")] {
            prefs.projects.push(serde_json::from_value(json!({
                "id":id, "name":name, "path":tmp.path(), "env":"SECRET", "startup_cmd":"SECRET",
                "ssh": (id==4).then_some("server")
            }))?);
        }
        prefs.projects[2].path.push("missing");
        let mut scope = SyncScope::capture(&prefs, Some(2), "workspace.all")?;
        scope.prepare_picker(&[1, 999]);
        assert!(!scope.valid_selection());
        let choices = scope.choices.as_mut().unwrap();
        assert_eq!(choices.len(), 3);
        for (c, r) in choices.iter_mut().zip(scope.rows.iter()) {
            c.available = Some(local_folder(r["path"].as_str().unwrap()));
        }
        assert!(choices[0].bound && !choices[1].bound);
        select(choices, "", Selection::Matches);
        assert!(choices[0].selected && choices[1].selected && !choices[2].selected);
        select(choices, "私人", Selection::Invert);
        assert!(choices[0].selected && !choices[1].selected);
        select(choices, "私人", Selection::Clear);
        assert!(!choices.iter().any(|c| c.selected));
        select(choices, "fardock", Selection::Toggle(0));
        select(choices, "", Selection::Toggle(2));
        assert!(scope.matches(&prefs, Some(2), "workspace.all"));
        prefs.projects[0].name = "changed".into();
        assert!(!scope.matches(&prefs, Some(2), "workspace.all"));
        assert_eq!(
            scope.into_projects(),
            json!([{"id":1,"name":"FarDock","path":tmp.path()}])
        );
        Ok(())
    }

    #[test]
    fn project_picker_limits_selected_payload_not_workspace() -> anyhow::Result<()> {
        let mut prefs = Settings::default();
        for id in 1..=200 {
            prefs.projects.push(serde_json::from_value(json!({
                "id":id,"name":"demo","path":"p".repeat(320)
            }))?);
        }
        let mut scope = SyncScope::capture(&prefs, None, "workspace.all")?;
        scope.prepare_picker(&[]);
        let choices = scope.choices.as_mut().unwrap();
        for c in choices.iter_mut() {
            c.available = Some(true);
        }
        select(choices, "", Selection::Matches);
        assert!(!scope.valid_selection());
        let choices = scope.choices.as_mut().unwrap();
        select(choices, "", Selection::Clear);
        select(choices, "", Selection::Toggle(7));
        assert!(scope.valid_selection());
        assert_eq!(scope.into_projects().as_array().unwrap().len(), 1);
        Ok(())
    }
}
