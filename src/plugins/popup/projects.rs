//! Project selection reuses the home sidebar's exact tree layout, folder
//! hierarchy, icons, and row chrome. Neither the search query nor data for
//! unselected projects crosses the plugin boundary.
use super::{Pick, Popup, Workspace};
use crate::{
    find::Line,
    plugins::exchange::{ProjectChoice, SyncScope},
    style::*,
    tree::{
        chrome, node_icon, picker,
        sidebar::{TreeMetrics, count_chip},
    },
};
use gpui::{Context, Div, Pixels, Size, div, prelude::*, px, rgb, rgba};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};

#[derive(Clone)]
enum Selection {
    Toggle(usize),
    ToggleGroup(Vec<usize>),
    Matches,
    Invert,
    Clear,
}

fn select(choices: &mut [ProjectChoice], filter: &str, action: Selection) {
    match action {
        Selection::ToggleGroup(indices) => {
            let eligible: Vec<usize> = indices
                .into_iter()
                .filter(|&i| choices.get(i).is_some_and(|c| c.available == Some(true)))
                .collect();
            let all_selected =
                !eligible.is_empty() && eligible.iter().all(|&i| choices[i].selected);
            for i in eligible {
                choices[i].selected = !all_selected;
            }
        }
        other => {
            for (index, c) in choices.iter_mut().enumerate() {
                if c.available != Some(true) {
                    continue;
                }
                if matches!(other, Selection::Clear) {
                    c.selected = false;
                } else if c.search.contains(filter) {
                    match other {
                        Selection::Matches => c.selected = true,
                        Selection::Invert => c.selected = !c.selected,
                        Selection::Toggle(i) if i == index => c.selected = !c.selected,
                        _ => {}
                    }
                }
            }
        }
    }
}

fn apply_availability(choices: &mut [ProjectChoice], available: &[bool]) {
    for (c, &ok) in choices.iter_mut().zip(available) {
        c.available = Some(ok);
        c.selected = ok;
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
                    apply_availability(choices, &available);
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

fn checkbox_view(checked: bool, partial: bool, enabled: bool, p: Theme) -> Div {
    row()
        .flex_none()
        .size(px(15.))
        .rounded(px(4.))
        .justify_center()
        .border_1()
        .border_color(rgb(if checked || partial {
            p.primary
        } else if enabled {
            p.muted
        } else {
            p.line
        }))
        .when(checked || partial, |d| {
            d.bg(rgb(p.primary)).child(icon(
                if partial && !checked { MINUS } else { CHECK },
                11.,
                p.on_primary,
            ))
        })
}

enum PickerRow {
    Folder {
        id: u64,
        depth: usize,
        name: String,
        color: Option<u32>,
        icon: Option<String>,
        collapsed: bool,
        child_indices: Vec<usize>,
    },
    Project {
        index: usize,
        depth: usize,
    },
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

    fn toggle_picker_folder(&mut self, folder_id: u64, cx: &mut Context<Self>) {
        if let Some(scope) = self
            .plugins
            .popup
            .as_mut()
            .and_then(Popup::project_scope_mut)
        {
            if !scope.collapsed_folders.remove(&folder_id) {
                scope.collapsed_folders.insert(folder_id);
            }
            cx.notify();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_folder_row(
        &self,
        id: u64,
        depth: usize,
        name: &str,
        color: Option<u32>,
        mark: Option<&str>,
        collapsed: bool,
        child_indices: Vec<usize>,
        choices: &[ProjectChoice],
        metrics: &TreeMetrics,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let dense = self.prefs.appearance.dense;
        let light = self.prefs.light;
        let count = child_indices.len();
        let eligible: Vec<usize> = child_indices
            .iter()
            .copied()
            .filter(|&i| choices.get(i).is_some_and(|c| c.available == Some(true)))
            .collect();
        let sel_count = eligible.iter().filter(|&&i| choices[i].selected).count();
        let all_sel = !eligible.is_empty() && sel_count == eligible.len();
        let partial = sel_count > 0 && !all_sel;
        let layout = metrics.layout(depth, true, false, count);
        let accent_bar_top = ((metrics.height - 12.) * 0.5).max(0.).floor();
        let shell =
            chrome::RowShellSpec::new(true, !collapsed, false, dense, light, metrics, layout);
        chrome::tree_row_shell(("sync-folder", id), shell, p)
            .when_some(color, |e, accent| {
                e.child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top(px(accent_bar_top))
                        .w(px(2.))
                        .h(px(12.))
                        .rounded_full()
                        .bg(rgb(accent))
                        .opacity(0.55),
                )
            })
            .child(
                row()
                    .w(px(TreeMetrics::ARROW))
                    .flex_none()
                    .justify_center()
                    .child(p.tree_icon(if collapsed { CHEVRON } else { DOWN }, 12., p.muted)),
            )
            .child(
                node_icon(true, color, mark, None, p)
                    .size(px(19.))
                    .flex_none(),
            )
            .child(
                text(name, if dense { 11. } else { 12. }, p.sub)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(count_chip(count, None, p))
            .child(
                row()
                    .id(("sync-folder-check", id))
                    .flex_none()
                    .pl(px(4.))
                    .pr(px(2.))
                    .h_full()
                    .items_center()
                    .when(!eligible.is_empty(), |el| {
                        el.cursor_pointer()
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                ui.select_projects(
                                    Selection::ToggleGroup(child_indices.clone()),
                                    cx,
                                );
                            }))
                    })
                    .child(checkbox_view(all_sel, partial, !eligible.is_empty(), p)),
            )
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.stop_propagation();
                ui.toggle_picker_folder(id, cx);
            }))
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_project_row(
        &self,
        index: usize,
        depth: usize,
        c: &ProjectChoice,
        item: &serde_json::Value,
        metrics: &TreeMetrics,
        p: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let name = item["name"]
            .as_str()
            .filter(|s| crate::plugins::contributions::label(s, 512))
            .unwrap_or("—");
        let path = item["path"].as_str().unwrap_or("—");
        let pid = item["id"].as_u64();
        let proj = pid.and_then(|id| self.prefs.project(id));
        let color = proj.and_then(|pr| pr.color);
        let mark = proj.and_then(|pr| pr.icon.as_deref());
        let tool = proj
            .and_then(|pr| pr.default_app())
            .or_else(|| item["tool"].as_str().map(crate::remote::parse_remote_tool));
        let ready = c.available == Some(true);
        let (tag, tag_color) = match c.available {
            None => (self.t("检查中", "Checking"), p.muted),
            Some(false) => (self.t("不可用", "Unavailable"), p.red),
            Some(true) if c.bound => (self.t("已绑定", "Bound"), p.green),
            Some(true) => (self.t("未绑定", "Not bound"), p.muted),
        };
        let dense = self.prefs.appearance.dense;
        let light = self.prefs.light;
        let layout = metrics.layout(depth, false, false, 0);
        let accent_bar_h = if c.selected { 16. } else { 12. };
        let accent_bar_top = ((metrics.height - accent_bar_h) * 0.5).max(0.).floor();
        let shell =
            chrome::RowShellSpec::new(false, false, c.selected, dense, light, metrics, layout);
        chrome::tree_row_shell(("sync-project", index), shell, p)
            .when_some(color, |e, accent| {
                e.child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top(px(accent_bar_top))
                        .w(px(2.))
                        .h(px(accent_bar_h))
                        .rounded_full()
                        .bg(rgb(accent))
                        .opacity(if c.selected { 1.0 } else { 0.55 }),
                )
            })
            .child(
                node_icon(false, color, mark, tool, p)
                    .size(px(19.))
                    .flex_none(),
            )
            .child(
                text(
                    name,
                    if dense { 12. } else { 13. },
                    if c.selected {
                        p.text
                    } else if ready {
                        p.sub
                    } else {
                        p.muted
                    },
                )
                .font_weight(gpui::FontWeight::MEDIUM)
                .flex_1()
                .min_w_0()
                .truncate(),
            )
            .child(text(tag, 11., tag_color).flex_none())
            .child(
                row()
                    .flex_none()
                    .pl(px(4.))
                    .pr(px(2.))
                    .h_full()
                    .items_center()
                    .child(checkbox_view(c.selected, false, ready, p)),
            )
            .tooltip(p.tip(format!("{name}\n{path}")))
            .when(ready, |d| {
                d.on_click(cx.listener(move |ui, _, _, cx| {
                    cx.stop_propagation();
                    ui.select_projects(Selection::Toggle(index), cx);
                }))
            })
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

        // Map project ID -> choice index inside `scope.rows`.
        let mut idx_by_id: HashMap<u64, usize> = HashMap::new();
        for (i, row_val) in scope.rows.iter().enumerate() {
            if let Some(id) = row_val["id"].as_u64() {
                idx_by_id.insert(id, i);
            }
        }
        // Build ordered tree mirroring the home sidebar (`picker::ordered`).
        let tree_items = picker::ordered(&self.prefs, None, true);
        let mut seen_indices = HashSet::new();
        let mut flat: Vec<(PickerRow, bool)> = Vec::new();
        let mut folder_stack: Vec<usize> = Vec::new();
        let mut visible_proj_indices: Vec<usize> = Vec::new();
        for item in &tree_items {
            // Trim folder stack to ancestors of current item.
            folder_stack.truncate(item.depth);
            match item.node {
                picker::Node::Folder(f) => {
                    let pos = flat.len();
                    flat.push((
                        PickerRow::Folder {
                            id: f.id,
                            depth: item.depth,
                            name: f.name.clone(),
                            color: f.color,
                            icon: f.icon.clone(),
                            collapsed: scope.collapsed_folders.contains(&f.id),
                            child_indices: Vec::new(),
                        },
                        false,
                    ));
                    folder_stack.push(pos);
                }
                picker::Node::Project(pr) => {
                    if let Some(&idx) = idx_by_id.get(&pr.id) {
                        seen_indices.insert(idx);
                        let matched = choices[idx].search.contains(&filter);
                        if matched {
                            visible_proj_indices.push(idx);
                        }
                        for &fpos in &folder_stack {
                            if let PickerRow::Folder { child_indices, .. } = &mut flat[fpos].0 {
                                child_indices.push(idx);
                            }
                            if matched {
                                flat[fpos].1 = true;
                            }
                        }
                        flat.push((
                            PickerRow::Project {
                                index: idx,
                                depth: item.depth,
                            },
                            matched,
                        ));
                    }
                }
            }
        }
        // Append any eligible row not present in `prefs.order`.
        for idx in 0..scope.rows.len() {
            if !seen_indices.contains(&idx) {
                let matched = choices[idx].search.contains(&filter);
                if matched {
                    visible_proj_indices.push(idx);
                }
                flat.push((
                    PickerRow::Project {
                        index: idx,
                        depth: 0,
                    },
                    matched,
                ));
            }
        }

        let matches = visible_proj_indices.len();
        let hidden = selected
            - visible_proj_indices
                .iter()
                .filter(|&&i| choices[i].selected)
                .count();

        let dialog_w = (size.width - px(32.)).min(px(520.));
        let metrics = TreeMetrics::new(f32::from(dialog_w) - 32., self.prefs.appearance.dense);

        let mut list_children = Vec::new();
        let mut hidden_below_depth: Option<usize> = None;
        for (entry, show) in flat {
            let depth = match &entry {
                PickerRow::Folder { depth, .. } | PickerRow::Project { depth, .. } => *depth,
            };
            if hidden_below_depth.is_some_and(|d| depth > d) {
                continue;
            }
            hidden_below_depth = None;
            if !show {
                continue;
            }
            match entry {
                PickerRow::Folder {
                    id,
                    depth,
                    name,
                    color,
                    icon: mark,
                    collapsed,
                    child_indices,
                } => {
                    if child_indices.is_empty() {
                        continue;
                    }
                    let effective_collapsed = collapsed && filter.is_empty();
                    if effective_collapsed {
                        hidden_below_depth = Some(depth);
                    }
                    list_children.push(
                        self.sync_folder_row(
                            id,
                            depth,
                            &name,
                            color,
                            mark.as_deref(),
                            effective_collapsed,
                            child_indices,
                            choices,
                            &metrics,
                            p,
                            cx,
                        )
                        .into_any_element(),
                    );
                }
                PickerRow::Project { index, depth } => {
                    list_children.push(
                        self.sync_project_row(
                            index,
                            depth,
                            &choices[index],
                            &scope.rows[index],
                            &metrics,
                            p,
                            cx,
                        )
                        .into_any_element(),
                    );
                }
            }
        }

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
                            ui.select_projects(action.clone(), cx);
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
            .h((size.height - px(306.)).clamp(px(80.), px(390.)))
            .min_h_0()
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
            .children(list_children);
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
                    .when(prompt.keyboard_nav && prompt.cursor == 0, |d| {
                        d.border_color(rgb(p.accent))
                    })
                    .on_click(cx.listener(|ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.click_plugin_row(0, cx);
                    })),
            )
            .child(
                p.primary("sync-project-confirm")
                    .child(format!(
                        "{} ({selected})",
                        self.t("同步并绑定", "Sync and bind")
                    ))
                    .when(!valid, |d| d.opacity(0.45).cursor_default())
                    .when(prompt.keyboard_nav && prompt.cursor == 1, |d| {
                        d.border_1().border_color(rgb(p.text))
                    })
                    .when(valid, |d| {
                        d.on_click(cx.listener(|ui, _, _, cx| {
                            cx.stop_propagation();
                            ui.click_plugin_row(1, cx);
                        }))
                    }),
            );
        let dialog = p
            .floating_menu("sync-project-dialog")
            .w(dialog_w)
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
            .child(footer);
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
        for (id, name) in [(1, "CLI-Manager"), (2, "私人"), (3, "missing"), (4, "SSH")] {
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
        select(choices, "cli-manager", Selection::Toggle(0));
        select(choices, "", Selection::Toggle(2));
        assert!(scope.matches(&prefs, Some(2), "workspace.all"));
        prefs.projects[0].name = "changed".into();
        assert!(!scope.matches(&prefs, Some(2), "workspace.all"));
        assert_eq!(
            scope.into_projects(),
            json!([{"id":1,"name":"CLI-Manager","path":tmp.path()}])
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

    #[test]
    fn exchange_capture_includes_folder_group_tool_icon_and_color() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut prefs = Settings::default();
        let f_root = prefs.create_folder("Work".into(), None)?;
        let f_sub = prefs.create_folder("Rust".into(), Some(f_root))?;
        let pid = prefs.select(tmp.path().to_path_buf());
        prefs.move_node(pid, Some(f_sub), None)?;
        let pr = prefs.project_mut(pid).unwrap();
        pr.tool = Some(crate::model::Tool::Codex);
        pr.icon = Some("code".into());
        pr.color = Some(0x3b82f6);
        let scope = SyncScope::capture(&prefs, Some(pid), "workspace.all")?;
        let row = &scope.rows[0];
        assert_eq!(row["group"], json!(["Work", "Rust"]));
        assert_eq!(row["tool"], json!("codex"));
        assert_eq!(row["icon"], json!("code"));
        assert_eq!(row["color"], json!(0x3b82f6u32));
        Ok(())
    }

    #[test]
    fn apply_availability_selects_all_available_by_default() -> anyhow::Result<()> {
        let mut prefs = Settings::default();
        for id in 1..=3 {
            prefs.projects.push(serde_json::from_value(json!({
                "id": id, "name": format!("p{id}"), "path": format!("/tmp/p{id}")
            }))?);
        }
        let mut scope = SyncScope::capture(&prefs, None, "workspace.all")?;
        scope.prepare_picker(&[]);
        let choices = scope.choices.as_mut().unwrap();
        assert!(choices.iter().all(|c| !c.selected));
        apply_availability(choices, &[true, false, true]);
        assert_eq!(choices[0].available, Some(true));
        assert!(choices[0].selected);
        assert_eq!(choices[1].available, Some(false));
        assert!(!choices[1].selected);
        assert_eq!(choices[2].available, Some(true));
        assert!(choices[2].selected);
        Ok(())
    }
}
