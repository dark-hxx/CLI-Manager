use super::{
    Extensions, Library, Update,
    deploy::{Agent, Status},
    local::{self, Issue, Server},
};
use crate::{style::*, workspace::Workspace};
use gpui::{ClipboardItem, Div, FontWeight, Keystroke, prelude::*, px, rgb};
use std::path::{Path, PathBuf};

pub(super) enum Removal {
    Mcp(String, Server),
    Skill(PathBuf),
}

impl Removal {
    fn apply(&self, library: &mut Library) -> bool {
        match self {
            Self::Mcp(name, server) if library.mcp.servers.get(name) == Some(server) => {
                library.mcp.servers.remove(name);
                library.change_key(name, None);
                true
            }
            Self::Skill(path) if library.skills.contains(path) => {
                library.skills.retain(|p| p != path);
                library.records.remove(path);
                true
            }
            _ => false,
        }
    }
}

impl Extensions {
    pub(super) fn search(&self) -> String {
        self.query.query.trim().to_lowercase()
    }

    fn candidates(&self, library: &Library) -> Vec<PathBuf> {
        self.discovered
            .iter()
            .filter(|dir| !library.skills.iter().any(|p| local::same_path(p, dir)))
            .cloned()
            .collect()
    }
}

impl Workspace {
    pub(super) fn library_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let name = key.key.as_str();
        let ctrl = key.modifiers.control && !key.modifiers.alt && !key.modifiers.shift;
        if self.extensions.removing.is_some() {
            if name == "escape" {
                self.extensions.removing = None;
                cx.notify();
            }
            return true;
        }
        if !self.extensions.searching && self.order_key(key, cx) {
            return true;
        }
        if ctrl && name == "s" && !self.extensions.skills {
            self.preview_target(None, cx);
            return true;
        }
        if ctrl && name == "f" {
            if (self.extensions.skills && self.prefs.extensions.skills.is_empty())
                || (!self.extensions.skills && self.prefs.extensions.mcp.servers.is_empty())
            {
                return true;
            }
            self.preedit.clear();
            self.extensions.selected = None;
            self.extensions.searching = true;
            self.extensions.query.all = !self.extensions.query.query.is_empty();
        } else if self.extensions.searching {
            let line = &mut self.extensions.query;
            match name {
                "escape" | "enter" | "tab" => {
                    if name == "escape" {
                        *line = Default::default();
                    }
                    self.extensions.searching = false;
                    self.preedit.clear();
                }
                "a" if ctrl => line.all = !line.query.is_empty(),
                "c" if ctrl && line.all => {
                    cx.write_to_clipboard(ClipboardItem::new_string(line.query.clone()))
                }
                "v" if ctrl => self.paste(cx),
                "left" | "right" | "home" | "end" | "backspace" | "delete" => line.edit(name),
                "n" if ctrl && !self.extensions.skills => self.open_mcp_editor(None, cx),
                _ => return ctrl,
            }
        } else if name == "escape" && self.extensions.detail.is_some() {
            self.extensions.detail = None;
        } else if name == "escape" && !self.extensions.discovered.is_empty() {
            self.extensions.discovered.clear();
            self.extensions.picked.clear();
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn library_search(&self, count: usize, total: usize, p: Theme, cx: &Context<Self>) -> Div {
        let line = &self.extensions.query;
        let hint = if self.extensions.skills {
            self.t(
                "搜索名称、路径、来源或提交",
                "Search name, path, origin or commit",
            )
        } else {
            self.t(
                "搜索名称、命令或参数",
                "Search names, commands or arguments",
            )
        };
        let field = if self.extensions.searching {
            self.line_field(line, hint, p, cx)
        } else {
            let blank = line.query.is_empty();
            row()
                .h(px(30.))
                .px(px(9.))
                .gap(px(8.))
                .flex_1()
                .min_w_0()
                .rounded_md()
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(p.line))
                .child(icon(SEARCH, 14., p.muted))
                .child(
                    text(
                        if blank { hint } else { &line.query },
                        13.,
                        if blank { p.muted } else { p.text },
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate(),
                )
        };
        row()
            .flex_none()
            .gap(px(8.))
            .child(
                field
                    .id("extension-query")
                    .cursor_text()
                    .tooltip(p.tip("Ctrl+F"))
                    .on_click(cx.listener(|ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.extensions.selected = None;
                        ui.extensions.searching = true;
                        cx.notify();
                    })),
            )
            .when(!line.query.is_empty(), |el| {
                el.child(
                    p.icon_button("extension-query-clear", CROSS)
                        .tooltip(p.tip(self.t("清空搜索", "Clear search")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.extensions.query = Default::default();
                            ui.preedit.clear();
                            cx.notify();
                        })),
                )
            })
            .child(p.badge(format!("{count} / {total}")).rounded_full())
    }

    pub(super) fn remove_prompt(&self, item: &Removal, p: Theme, cx: &Context<Self>) -> Div {
        let title = match item {
            Removal::Mcp(name, _) => name.clone(),
            Removal::Skill(dir) => dir.display().to_string(),
        };
        let description = self.t(
            "只移除 CLI-Manager 里的引用或定义。来源文件和已投放的项目文件不变。",
            "Only the CLI-Manager entry will be removed. Source and deployed files stay intact.",
        );
        col()
            .flex_none()
            .p(px(16.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.rail))
            .gap(px(10.))
            .child(
                text(
                    self.t("从本地清单移除？", "Remove from local library?"),
                    16.,
                    p.text,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(text(title, 13., p.text))
            .child(text(description, 13., p.sub))
            .child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        p.button("cancel-removal", self.t("取消", "Cancel"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.extensions.removing = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        p.button("confirm-removal", self.t("确认移除", "Remove"))
                            .text_color(rgb(p.red))
                            .on_click(cx.listener(|ui, _, _, cx| ui.remove_extension(cx))),
                    ),
            )
    }

    fn remove_extension(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let Some(item) = self.extensions.removing.take() else {
            return;
        };
        if item.apply(&mut self.prefs.extensions) {
            match item {
                Removal::Mcp(name, _) => {
                    self.extensions.delivery.mcp_checks.remove(&name);
                }
                Removal::Skill(dir) => {
                    self.extensions.detail = None;
                    self.extensions.status.remove(&dir);
                    self.extensions
                        .delivery
                        .skill_checks
                        .retain(|(path, _), _| path != &dir);
                }
            }
            self.extensions.query = Default::default();
            self.save_provider_change(
                self.t("已从本地清单移除", "Removed from local library")
                    .into(),
                cx,
            );
        } else {
            self.show(
                self.t("清单已变化，未移除。", "Library changed. Nothing removed."),
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn mcp_check_badge(&self, status: Status, p: Theme) -> Div {
        let (label, color) = match status {
            Status::Missing => (self.t("未添加", "Missing"), p.muted),
            Status::Matches => (self.t("磁盘一致", "Matches"), p.green),
            Status::Differs => (self.t("同名冲突", "Conflict"), p.red),
        };
        p.badge(label).rounded_full().text_color(rgb(color))
    }

    pub(super) fn mcp_rows(&self, p: Theme, cx: &Context<Self>) -> Div {
        use super::order::Item;
        let lib = &self.prefs.extensions;
        let items = lib.visible(false, &self.extensions.search());
        let count = items.len();
        let mut panel = col().gap(px(10.)).flex_none().child(self.library_search(
            count,
            lib.mcp.servers.len(),
            p,
            cx,
        ));
        if items.is_empty() {
            return panel.child(self.no_extension_matches(p));
        }
        if let Some(target) = self.extension_target() {
            let msg = format!(
                "{}  ·  {}   ·   {}",
                self.t("项目配置", "Project"),
                target.name,
                self.t(
                    "单独核对 .mcp.json，不影响 CLI 选择",
                    "Check .mcp.json separately; CLI selections are unchanged"
                )
            );
            panel = panel.child(
                row()
                    .gap(px(6.))
                    .child(text(msg, 12., p.muted).min_w_0().flex_1().truncate())
                    .child(
                        p.button("inspect-mcp", self.t("核对项目", "Check project"))
                            .h(px(26.))
                            .on_click(cx.listener(|ui, _, _, cx| ui.inspect_local_mcp(None, cx))),
                    ),
            );
        }
        panel.children(items.into_iter().enumerate().filter_map(|(idx, item)| {
            let Item::Mcp(name) = &item else { return None };
            let server = &lib.mcp.servers[name];
            let edit = name.clone();
            let remove = name.clone();
            let check = name.clone();
            let cmd = std::iter::once(server.command.as_str())
                .chain(server.args.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            let source = if lib.imported.contains(name) {
                self.t("JSON 导入", "JSON import")
            } else {
                self.t("本地清单", "Local library")
            };
            let title = col()
                .flex_1()
                .min_w_0()
                .gap(px(3.))
                .child(
                    text(name, 14., p.text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate(),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .min_w_0()
                        .overflow_hidden()
                        .child(
                            text(&server.command, 11., p.accent)
                                .max_w(gpui::relative(0.45))
                                .truncate()
                                .px(px(6.))
                                .py(px(2.))
                                .bg(rgb(p.active))
                                .rounded_md(),
                        )
                        .child(p.badge("stdio").rounded_md())
                        .child(text(source, 12., p.muted).min_w_0().flex_1().truncate()),
                )
                .id(format!("entry-{name}"))
                .tooltip(p.tip(format!(
                    "{}: {name}\n{cmd}\n{source}",
                    self.t("服务标识", "Server key")
                )));
            let line = row()
                .gap(px(8.))
                .child(self.grip(item.clone(), idx, count, p, cx))
                .child(title)
                .when_some(
                    self.extensions.delivery.mcp_checks.get(name),
                    |el, status| el.child(self.mcp_check_badge(*status, p)),
                )
                .child(self.cli_toggles(name, p, cx))
                .child(gpui::div().w(px(1.)).h(px(19.)).bg(rgb(p.line)))
                .when(self.extension_target().is_some(), |el| {
                    el.child(
                        p.icon_button(format!("project-{name}"), REFRESH)
                            .tooltip(p.tip(self.t("预览此项在项目中的配置", "Preview in project")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.inspect_local_mcp(Some(&check), cx)
                            })),
                    )
                })
                .child(
                    p.icon_button(format!("edit-mcp-{name}"), PEN)
                        .tooltip(p.tip(self.t("编辑 MCP", "Edit MCP")))
                        .on_click(
                            cx.listener(move |ui, _, _, cx| ui.open_mcp_editor(Some(&edit), cx)),
                        ),
                )
                .child(
                    p.icon_button(format!("remove-mcp-{name}"), TRASH)
                        .tooltip(p.tip(self.t("移除定义", "Remove definition")))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(server) = ui.prefs.extensions.mcp.servers.get(&remove) {
                                ui.extensions.searching = false;
                                ui.preedit.clear();
                                ui.extensions.removing =
                                    Some(Removal::Mcp(remove.clone(), server.clone()));
                                cx.notify();
                            }
                        })),
                );
            Some(self.ordered_entry(item, idx, p, cx).child(line))
        }))
    }
    fn no_extension_matches(&self, p: Theme) -> Div {
        self.extension_empty(
            self.t("没有匹配项", "No matches"),
            self.t(
                "试试其他关键词，或清空搜索。",
                "Try another keyword or clear the search.",
            ),
            p,
        )
    }

    pub(super) fn skill_rows(&self, p: Theme, cx: &Context<Self>) -> Div {
        use super::order::Item;
        let lib = &self.prefs.extensions;
        let items = lib.visible(true, &self.extensions.search());
        let count = items.len();
        let panel = col().flex_none().gap(px(10.)).child(self.library_search(
            count,
            lib.skills.len(),
            p,
            cx,
        ));
        if items.is_empty() {
            return panel.child(self.no_extension_matches(p));
        }
        panel.children(items.iter().enumerate().filter_map(|(idx, item)| {
            let Item::Skill(dir) = item else { return None };
            let open = dir.clone();
            let remove = dir.clone();
            let inspect = dir.clone();
            let expanded = self
                .extensions
                .detail
                .as_ref()
                .filter(|(path, _)| path == dir);
            let (label, color) = match self.extensions.status.get(dir) {
                Some(true) => (self.t("可用", "Available"), p.green),
                Some(false) => (self.t("不可用", "Unavailable"), p.red),
                None => (self.t("未检查", "Unchecked"), p.muted),
            };
            Some(
                self.ordered_entry(item.clone(), idx, p, cx)
                    .child(
                        row()
                            .gap(px(8.))
                            .child(self.grip(item.clone(), idx, count, p, cx))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.))
                                    .child(
                                        text(crate::model::folder_name(dir), 14., p.text)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate(),
                                    )
                                    .child(self.skill_metadata(dir, p, cx)),
                            )
                            .child(self.skill_installs(dir, p, cx))
                            .child(
                                p.badge(label)
                                    .text_color(rgb(color))
                                    .rounded_full()
                                    .id(format!("skill-folder-status-{}", dir.display()))
                                    .tooltip(p.tip(self.t(
                                        "本地引用目录的检查结果，不是 CLI 安装状态",
                                        "Local folder check, not CLI installation status",
                                    ))),
                            )
                            .child(
                                p.icon_button(format!("open-skill-{}", dir.display()), FOLDER)
                                    .tooltip(p.tip(self.t("打开目录", "Open folder")))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        let path = open.clone();
                                        ui.extension_io(cx, move || {
                                            if local::skill(&path) {
                                                Ok(Update::Open(path))
                                            } else {
                                                Err(Issue::Missing)
                                            }
                                        });
                                    })),
                            )
                            .child(
                                p.icon_button(format!("remove-skill-{}", dir.display()), TRASH)
                                    .tooltip(p.tip(self.t("移除引用", "Remove reference")))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.extensions.searching = false;
                                        ui.preedit.clear();
                                        ui.extensions.removing =
                                            Some(Removal::Skill(remove.clone()));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                p.icon_button(
                                    format!("detail-skill-{}", dir.display()),
                                    if expanded.is_some() { DOWN } else { CHEVRON },
                                )
                                .tooltip(
                                    p.tip(self.t("展开或收起 SKILL.md", "Toggle SKILL.md preview")),
                                )
                                .on_click(cx.listener(
                                    move |ui, _, _, cx| {
                                        if ui
                                            .extensions
                                            .detail
                                            .take()
                                            .is_some_and(|(path, _)| path == inspect)
                                        {
                                            cx.notify();
                                        } else {
                                            let path = inspect.clone();
                                            ui.extension_io(cx, move || {
                                                Ok(Update::Detail(
                                                    path.clone(),
                                                    local::skill_detail(&path).unwrap_or_default(),
                                                ))
                                            });
                                        }
                                    },
                                )),
                            ),
                    )
                    .when_some(expanded, |el, (_, body)| {
                        el.child(self.skill_details(dir, body, p, cx))
                    }),
            )
        }))
    }
    fn skill_details(&self, dir: &Path, body: &str, p: Theme, cx: &Context<Self>) -> Div {
        col()
            .flex_none()
            .border_t_1()
            .border_color(rgb(p.line))
            .pt(px(8.))
            .gap(px(7.))
            .child(self.skill_provenance(dir, body, p, cx))
            .child(text(dir.join("SKILL.md").display().to_string(), 12., p.sub))
            .when(body.is_empty(), |el| {
                el.child(text(
                    self.t(
                        "正文为空或无法安全读取 SKILL.md，请检查目录、大小与编码。",
                        "Empty or unreadable SKILL.md. Check the folder, size and encoding.",
                    ),
                    12.,
                    p.red,
                ))
            })
            .when(!body.is_empty(), |el| {
                el.child(
                    col()
                        .id(format!("skill-doc-{}", dir.display()))
                        .max_h(px(230.))
                        .overflow_y_scroll()
                        .bg(rgb(p.rail))
                        .p(px(10.))
                        .rounded_md()
                        .child(text(body, 13., p.text).flex_none()),
                )
            })
            .when(self.extension_target().is_some(), |el| {
                el.child(text(
                    self.t(
                        "预览前请确认来源可信，将读取该目录全部文件。",
                        "Preview reads the entire folder. Use trusted sources only.",
                    ),
                    12.,
                    p.sub,
                ))
                .child(
                    row()
                        .flex_wrap()
                        .gap(px(6.))
                        .children([Agent::Claude, Agent::Agents].map(|agent| {
                            let path = dir.to_owned();
                            let status = self
                                .extensions
                                .delivery
                                .skill_checks
                                .get(&(path.clone(), agent));
                            p.button(
                                format!("skill-deploy-{}", agent.folder()),
                                match agent {
                                    Agent::Claude => ".claude/skills",
                                    Agent::Agents => ".agents/skills",
                                },
                            )
                            .when_some(status, |el, state| {
                                el.child(self.mcp_check_badge(*state, p))
                            })
                            .tooltip(p.tip(self.t("预览项目投放", "Preview project deployment")))
                            .on_click(cx.listener(
                                move |ui, _, _, cx| ui.inspect_local_skill(path.clone(), agent, cx),
                            ))
                        })),
                )
            })
    }

    pub(super) fn discovered_skills(&self, p: Theme, cx: &Context<Self>) -> Div {
        let candidates = self.extensions.candidates(&self.prefs.extensions);
        let selected = &self.extensions.picked;
        let all = !candidates.is_empty() && selected.len() == candidates.len();
        let found = self.extensions.discovered.len();
        let new = candidates.len();
        col()
            .gap(px(9.))
            .flex_none()
            .child(text(
                format!(
                    "{} {found} · {} {new}",
                    self.t("已发现", "Found"),
                    self.t("可导入", "New")
                ),
                13.,
                p.sub,
            ))
            .child(
                col()
                    .id("discovered-skills")
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .gap(px(3.))
                    .children(candidates.into_iter().map(|path| {
                        let checked = selected.contains(&path);
                        row()
                            .id(format!("discover-{}", path.display()))
                            .flex_none()
                            .h(px(31.))
                            .gap(px(9.))
                            .px(px(8.))
                            .rounded_md()
                            .cursor_pointer()
                            .when(checked, |el| el.bg(rgb(p.active)))
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .child(
                                row()
                                    .size(px(16.))
                                    .flex_none()
                                    .border_1()
                                    .border_color(rgb(p.muted))
                                    .rounded_sm()
                                    .when(checked, |el| el.child(icon(CHECK, 14., p.accent))),
                            )
                            .child(text(path.display().to_string(), 13., p.text).truncate())
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                let picked = &mut ui.extensions.picked;
                                if !picked.remove(&path) {
                                    picked.insert(path.clone());
                                }
                                cx.notify();
                            }))
                    })),
            )
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .when(new > 0, |el| {
                        el.child(
                            p.button(
                                "select-discovered",
                                if all {
                                    self.t("取消全选", "Clear all")
                                } else {
                                    self.t("全选", "Select all")
                                },
                            )
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    if all {
                                        ui.extensions.picked.clear();
                                    } else {
                                        ui.extensions.picked = ui
                                            .extensions
                                            .candidates(&ui.prefs.extensions)
                                            .into_iter()
                                            .collect();
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        p.button("add-discovered", self.t("导入所选", "Import selected"))
                            .child(p.badge(selected.len().to_string()))
                            .when(selected.is_empty(), |el| el.opacity(0.5).cursor_default())
                            .when(!selected.is_empty(), |el| {
                                el.on_click(cx.listener(|ui, _, _, cx| {
                                    let paths: Vec<_> =
                                        ui.extensions.picked.iter().cloned().collect();
                                    ui.extension_io(cx, move || {
                                        if !paths.is_empty()
                                            && paths.iter().all(|p| local::skill(p))
                                        {
                                            Ok(Update::Skills(paths))
                                        } else {
                                            Err(Issue::Missing)
                                        }
                                    });
                                }))
                            }),
                    )
                    .child(
                        p.button("dismiss-discovered", self.t("取消", "Cancel"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.extensions.picked.clear();
                                ui.extensions.discovered.clear();
                                cx.notify();
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovered_references_are_opt_in_and_exclude_existing_paths() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let existing = temp.path().join("existing");
        let fresh = temp.path().join("new");
        let mut library = Library::default();
        library.add_skills(std::slice::from_ref(&existing)).unwrap();
        let mut state = Extensions {
            discovered: vec![existing.clone(), fresh.clone()],
            ..Default::default()
        };
        assert!(state.picked.is_empty());
        assert_eq!(state.candidates(&library), std::slice::from_ref(&fresh));
        state.picked.insert(fresh);
        state.blur();
        assert!(state.picked.is_empty());
        assert!(state.discovered.is_empty());
        assert_eq!(library.skills, [existing]);
        Ok(())
    }

    #[test]
    fn removal_rechecks_identity_and_never_touches_files() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let marker = dir.path().join("SKILL.md");
        std::fs::write(&marker, "example")?;
        let mut library = Library::default();
        library.add_skills(&[dir.path().to_owned()]).unwrap();
        assert!(Removal::Skill(dir.path().to_owned()).apply(&mut library));
        assert!(library.skills.is_empty());
        assert_eq!(std::fs::read_to_string(&marker)?, "example");
        let before = Server {
            command: "demo".into(),
            args: vec![],
        };
        let mut after = before.clone();
        after.command = "updated".into();
        library.mcp.servers.insert("local".into(), after.clone());
        assert!(!Removal::Mcp("local".into(), before).apply(&mut library));
        assert_eq!(library.mcp.servers["local"], after);
        assert!(Removal::Mcp("local".into(), after).apply(&mut library));
        assert!(library.mcp.servers.is_empty());
        Ok(())
    }
}
