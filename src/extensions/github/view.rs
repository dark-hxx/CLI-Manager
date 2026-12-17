use super::{Context, Dialog, Plan, Preview, Step, TARGETS, Tool, Workspace};
use crate::style::*;
use gpui::{Div, FontWeight, div, prelude::*, px, rgb};

impl Workspace {
    pub(in crate::extensions) fn github_page(
        &self,
        d: &Dialog,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let lang = self.lang();
        let (index, title, primary) = match &d.step {
            Step::Source => (
                0,
                lang.t("选择仓库", "Repository"),
                lang.t("扫描仓库", "Scan repository"),
            ),
            Step::Pick(_) => (
                1,
                lang.t("选择 Skills", "Choose skills"),
                lang.t("下载并预览", "Download & review"),
            ),
            Step::Local => (
                0,
                lang.t("读取本地文件", "Read local files"),
                lang.t("重试", "Retry"),
            ),
            Step::Review(..) => (
                2,
                lang.t("核对内容", "Review files"),
                lang.t("信任并安装", "Trust & install"),
            ),
            Step::Done(_) => (
                3,
                lang.t("安装结果", "Installation results"),
                lang.t("返回 Skills", "Back to skills"),
            ),
        };
        let pending = d.pending.is_some();
        let busy = pending || d.publishing;
        let header = row()
            .gap(px(10.))
            .flex_none()
            .px(px(28.))
            .py(px(17.))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(icon(BRANCH, 19., p.accent))
            .child(
                text(
                    if d.local.is_some() {
                        lang.t("复制 Skill 到 CLI", "Copy skill to CLI")
                    } else {
                        lang.t("从 GitHub 安装 Skills", "Install skills from GitHub")
                    },
                    18.,
                    p.text,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(p.badge(title))
            .child(div().flex_1())
            .when(!d.publishing, |el| {
                el.child(
                    p.icon_button("close-github", CROSS)
                        .on_click(cx.listener(|ui, _, _, cx| ui.github_back(true, cx))),
                )
            });
        let body = if busy {
            let progress = if d.publishing {
                self.t("正在写入并核对文件…", "Publishing and verifying files…")
            } else if d.local.is_some() {
                self.t(
                    "正在读取本地文件，尚未复制…",
                    "Reading local files. Nothing copied yet…",
                )
            } else if index == 0 {
                self.t(
                    "正在解析提交并查找 SKILL.md…",
                    "Resolving commit and looking for SKILL.md…",
                )
            } else {
                self.t(
                    "正在下载并校验 Git 文件内容，尚未写入本地…",
                    "Downloading and verifying Git blobs. No local writes yet…",
                )
            };
            col()
                .gap(px(10.))
                .child(text(progress, 14., p.text))
                .child(text(&d.fields[0].query, 12., p.muted).truncate())
        } else {
            match &d.step {
                Step::Source => self.github_source(d,p,cx),
                Step::Pick(preview) => self.github_pick(d,preview,p,cx),
                Step::Local => col().when_some(d.local.as_ref(), |el, dir| el.child(text(dir.display().to_string(),13.,p.sub))),
                Step::Review(preview,plan) => self.github_review(d,preview.as_deref(),plan,p,cx),
                Step::Done(report) => col().gap(px(10.))
                    .child(text(self.t(
                        "核对结果仅代表磁盘状态。移除清单引用不会删除文件。",
                        "These are disk results only. Removing a reference leaves files intact.",
                    ),13.,p.sub))
                    .when_some(d.target.as_ref(), |el,(tool,home)| {
                        el.child(text(format!("{} · {}",tool.label(),home.join("skills").display()),13.,p.text))
                    })
                    .children(report.results.iter().map(|(label,ok)| {
                        row().gap(px(8.))
                            .child(dot(if *ok{p.green}else{p.red}))
                            .child(text(label,13.,if *ok{p.text}else{p.red}))
                    }))
                    .children(report.paths.iter().map(|path|text(path.display().to_string(),12.,p.muted))),
            }
        };
        let enabled = index != 1 || !d.selected.is_empty();
        let actions = row()
            .flex_none()
            .gap(px(9.))
            .px(px(28.))
            .py(px(12.))
            .border_t_1()
            .border_color(rgb(p.line))
            .when(index != 3, |el| el.child(div().flex_1()))
            .when(!d.publishing && index != 3, |el| {
                el.child(
                    p.button(
                        "back-github",
                        if index == 0 || pending || d.local.is_some() {
                            self.t("取消", "Cancel")
                        } else {
                            self.t("上一步", "Back")
                        },
                    )
                    .on_click(cx.listener(|ui, _, _, cx| ui.github_back(false, cx))),
                )
            })
            .when(!busy, |el| {
                el.child(
                    p.primary("next-github")
                        .h(px(32.))
                        .text_size(px(13.))
                        .child(primary)
                        .when(!enabled, |el| el.cursor_default().opacity(0.5))
                        .when(enabled, |el| {
                            el.on_click(cx.listener(|ui, _, _, cx| ui.github_next(cx)))
                        }),
                )
            });
        col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(header)
            .child(
                col()
                    .id(("github-page", index as usize))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(28.))
                    .py(px(20.))
                    .child(body.flex_none().min_w_0()),
            )
            .when_some(d.error.as_ref(), |el, error| {
                el.child(text(error, 13., p.red).px(px(28.)).py(px(8.)).flex_none())
            })
            .child(actions)
    }

    fn github_source(&self, d: &Dialog, p: Theme, cx: &Context<Self>) -> Div {
        let fields = [
            (
                self.t("公开仓库地址", "Public repository URL"),
                "https://github.com/owner/repo",
            ),
            (
                self.t(
                    "分支、标签或提交（可选）",
                    "Branch, tag or commit (optional)",
                ),
                "HEAD",
            ),
            (
                self.t("子目录（可选）", "Subdirectory (optional)"),
                "skills/example",
            ),
        ];
        let entry = |i: usize| {
            let line = &d.fields[i];
            let (title, hint) = fields[i];
            let active = d.focus == Some(i);
            col()
                .gap(px(8.))
                .flex_1()
                .min_w_0()
                .child(text(title, 13., p.text).font_weight(FontWeight::MEDIUM))
                .child(row().h(px(34.)).child(if active {
                    self.line_field(line, hint, p, cx).h_full().bg(rgb(p.bg))
                } else {
                    let empty = line.query.is_empty();
                    row().flex_1().min_w_0().h_full().child(
                        row()
                            .id(("github-input", i))
                            .h_full()
                            .flex_1()
                            .min_w_0()
                            .px(px(9.))
                            .rounded_md()
                            .cursor_text()
                            .bg(rgb(p.bg))
                            .border_1()
                            .border_color(rgb(p.line))
                            .hover(move |s| s.border_color(rgb(p.muted)))
                            .child(
                                text(
                                    if empty { hint } else { &line.query },
                                    13.,
                                    if empty { p.muted } else { p.text },
                                )
                                .truncate(),
                            )
                            .on_click(cx.listener(move |ui, _, window, cx| {
                                window.focus(&ui.focus, cx);
                                ui.preedit.clear();
                                if let Some(d) = &mut ui.extensions.github {
                                    d.focus(i);
                                }
                                cx.notify();
                            })),
                    )
                }))
        };
        let tip=self.t("支持 owner/repo、仓库、tree 目录或 SKILL.md 链接。分支名含 / 时请填写完整引用。","Use owner/repo, a repository, tree or SKILL.md link. Enter the full ref if it contains /.");
        let privacy=self.t("只请求 GitHub 公开内容，不发送令牌。先核对提交和文件，再确认安装；不会自动执行脚本。","Only public GitHub data is requested, without tokens. Review the commit and files before installing. Scripts are never run automatically.");
        col()
            .gap(px(15.))
            .child(
                col()
                    .p(px(18.))
                    .gap(px(12.))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.panel))
                    .child(entry(0))
                    .child(text(tip, 12., p.sub).line_height(px(18.)))
                    .child(
                        row()
                            .items_start()
                            .gap(px(12.))
                            .child(entry(1))
                            .child(entry(2)),
                    ),
            )
            .child(text(privacy, 13., p.sub).line_height(px(21.)))
    }

    fn github_revision(&self, preview: &Preview, p: Theme) -> Div {
        row()
            .gap(px(8.))
            .child(icon(BRANCH, 16., p.accent))
            .child(
                text(preview.repo.label(), 14., p.text)
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text(&preview.repo.reference, 12., p.sub)
                    .min_w_0()
                    .truncate(),
            )
            .child(
                p.badge(&preview.commit[..12])
                    .id("pinned-commit")
                    .tooltip(p.tip(preview.commit.clone())),
            )
    }

    fn github_pick(&self, d: &Dialog, preview: &Preview, p: Theme, cx: &Context<Self>) -> Div {
        let selected = d.selected.len();
        let count = preview.packages.iter().filter(|p| !p.blocked).count();
        let target = d.target.as_ref().map(|(t, _)| *t);
        let label = |tool: Option<Tool>| {
            tool.map(Tool::label)
                .unwrap_or(self.t("仅 CLI-Manager 本地库", "CLI-Manager library only"))
        };
        let opened = d.dropdown.is_some();
        let picker = col()
            .relative()
            .child(
                p.button("github-target", label(target))
                    .w(px(205.))
                    .child(div().flex_1())
                    .child(icon(DOWN, 13., p.sub))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |ui, _, _, cx| {
                            if let Some(d) = &mut ui.extensions.github {
                                if opened {
                                    d.dropdown = None;
                                } else {
                                    d.toggle_target();
                                }
                            }
                            cx.notify();
                        }),
                    ),
            )
            .when_some(d.dropdown, |el, active| {
                let menu = col()
                    .id("github-target-list")
                    .occlude()
                    .w(px(205.))
                    .rounded_md()
                    .shadow_lg()
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.panel))
                    .p(px(4.))
                    .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                        if let Some(d) = &mut ui.extensions.github {
                            d.dropdown = None;
                        }
                        cx.notify();
                    }))
                    .children(TARGETS.into_iter().enumerate().map(|(i, tool)| {
                        row()
                            .id(("github-destination", i))
                            .gap(px(10.))
                            .cursor_pointer()
                            .rounded_md()
                            .when(i == active, |s| s.bg(rgb(p.active)))
                            .px(px(9.))
                            .h(px(30.))
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .child(text(label(tool), 13., p.text).flex_1())
                            .when(tool == target, |el| el.child(icon(CHECK, 14., p.accent)))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.github_target(tool, cx)))
                    }));
                el.child(
                    div().absolute().left_0().bottom_0().child(
                        gpui::deferred(
                            gpui::anchored()
                                .position_mode(gpui::AnchoredPositionMode::Local)
                                .snap_to_window_with_margin(px(8.))
                                .child(menu),
                        )
                        .with_priority(4),
                    ),
                )
            });
        let destinations = row()
            .gap(px(10.))
            .child(text(self.t("安装到", "Install to"), 13., p.sub))
            .child(picker)
            .child(text(
                self.t("复制模式 · F4 选择目标", "Copy · F4 to choose target"),
                12.,
                p.muted,
            ));
        let note=self.t(
            "点文件、隐藏目录和嵌套 Skill 不包含在父包内。含链接、无效清单、不安全文件名或超限的包不可选。",
            "Hidden files and nested skills are excluded. Links, invalid manifests, unsafe paths and oversized packages are blocked.",
        );
        let select_all = if selected == count {
            self.t("清空选择", "Clear selection")
        } else {
            self.t("全选", "Select all")
        };
        col()
            .gap(px(12.))
            .child(self.github_revision(preview, p))
            .child(destinations)
            .when_some(d.target.as_ref(), |el, (_, home)| {
                el.child(text(
                    home.join("skills").display().to_string(),
                    12.,
                    p.accent,
                ))
            })
            .child(text(note, 12., p.sub))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        text(self.t("发现的 Skills", "Available skills"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(p.badge(format!("{selected} / {count}")))
                    .child(div().flex_1())
                    .child(p.button("github-all", select_all).on_click(cx.listener(
                        move |ui, _, _, cx| {
                            if let Some(d) = &mut ui.extensions.github
                                && let Step::Pick(items) = &d.step
                            {
                                d.selected.clear();
                                if selected != count {
                                    d.selected.extend(
                                        items
                                            .packages
                                            .iter()
                                            .enumerate()
                                            .filter_map(|(i, p)| (!p.blocked).then_some(i)),
                                    );
                                }
                                d.error = None;
                            }
                            cx.notify();
                        },
                    ))),
            )
            .child(
                col()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.panel))
                    .children(preview.packages.iter().enumerate().map(|(i, pkg)| {
                        let active = d.selected.contains(&i);
                        let name = if pkg.folder.is_empty() {
                            "SKILL.md".into()
                        } else {
                            format!("{}/SKILL.md", pkg.folder)
                        };
                        let info = if pkg.blocked {
                            self.t("不可安装", "Blocked").to_owned()
                        } else {
                            format!(
                                "{} {} · {} KiB",
                                pkg.count(),
                                self.t("个文件", "files"),
                                pkg.bytes.div_ceil(1024)
                            )
                        };
                        row()
                            .id(("github-choice", i))
                            .h(px(if pkg.description.is_empty() { 56. } else { 75. }))
                            .flex_none()
                            .gap(px(12.))
                            .px(px(12.))
                            .rounded_md()
                            .when(active, |el| el.bg(rgb(p.active)))
                            .when(!pkg.blocked, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(rgb(p.hover)))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        if let Some(d) = &mut ui.extensions.github {
                                            if !d.selected.remove(&i) {
                                                d.selected.insert(i);
                                            }
                                            d.error = None;
                                        }
                                        cx.notify();
                                    }))
                            })
                            .child(
                                row()
                                    .justify_center()
                                    .size(px(16.))
                                    .border_1()
                                    .border_color(rgb(p.sub))
                                    .rounded_sm()
                                    .when(active, |el| el.child(icon(CHECK, 13., p.accent))),
                            )
                            .child(
                                col()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(3.))
                                    .child(
                                        text(&pkg.name, 13., p.text)
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate(),
                                    )
                                    .when(!pkg.description.is_empty(), |el| {
                                        el.child(text(&pkg.description, 12., p.sub).truncate())
                                    })
                                    .child(text(&name, 12., p.muted).truncate()),
                            )
                            .tooltip(p.tip(format!("{name}\n{}", pkg.description)))
                            .when(!pkg.version.is_empty(), |el| {
                                el.child(p.badge(&pkg.version).max_w(px(90.)).truncate())
                            })
                            .when(pkg.skipped > 0, |el| {
                                el.child(p.badge(format!(
                                    "{} {}",
                                    self.t("已排除", "Excluded"),
                                    pkg.skipped
                                )))
                            })
                            .child(text(info, 12., if pkg.blocked { p.red } else { p.sub }))
                    })),
            )
    }

    fn github_review(
        &self,
        d: &Dialog,
        preview: Option<&Preview>,
        plan: &Plan,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let warning=self.t(
            "安装后 CLI 可能加载这些指令。请核对来源，只安装可信内容；不同内容的同名目录不会被覆盖。",
            "CLIs may load these instructions. Check the source and install only trusted content. Different existing files are not overwritten.",
        );
        col()
            .gap(px(11.))
            .when_some(preview, |el, preview| {
                el.child(self.github_revision(preview, p))
            })
            .child(text(warning, 13., p.accent).line_height(px(19.)))
            .child(text(
                if let Some(dir) = &d.local {
                    format!("{} · {}", self.t("本地来源", "Local source"), dir.display())
                } else {
                    format!("CLI-Manager · {}", plan.library.display())
                },
                12.,
                p.sub,
            ))
            .when_some(plan.target.as_ref(), |el, (tool, path)| {
                let base = path.join("skills");
                let dest = d
                    .local
                    .as_ref()
                    .and_then(|dir| dir.file_name())
                    .map(|name| base.join(name))
                    .unwrap_or(base);
                el.child(text(
                    format!(
                        "{} · {} · {}",
                        tool.label(),
                        self.t("复制", "Copy"),
                        dest.display()
                    ),
                    13.,
                    p.text,
                ))
            })
            .children(plan.bundles.iter().enumerate().map(|(i, bundle)| {
                let active = d.expanded == i;
                let details = if active && d.files {
                    bundle
                        .files
                        .iter()
                        .filter_map(|(path, bytes)| {
                            bytes
                                .as_ref()
                                .map(|b| format!("{}   ·   {} B", path.display(), b.len()))
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    String::new()
                };
                col()
                    .gap(px(8.))
                    .p(px(12.))
                    .bg(rgb(p.panel))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon(FOLDER, 14., p.accent))
                            .child(
                                text(&bundle.name, 13., p.text)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .children([false, true].map(|files| {
                                p.button(
                                    ("github-review", 2 * i + usize::from(files)),
                                    if files {
                                        self.t("文件清单", "Files")
                                    } else {
                                        "SKILL.md"
                                    },
                                )
                                .h(px(28.))
                                .when(active && d.files == files, |el| {
                                    el.bg(rgb(p.active)).text_color(rgb(p.accent))
                                })
                                .on_click(cx.listener(
                                    move |ui, _, _, cx| {
                                        if let Some(d) = &mut ui.extensions.github {
                                            d.expanded = i;
                                            d.files = files;
                                        }
                                        cx.notify();
                                    },
                                ))
                            })),
                    )
                    .when(active, |el| {
                        el.child(
                            col()
                                .id(("github-manifest", 2 * i + usize::from(d.files)))
                                .max_h(px(260.))
                                .overflow_y_scroll()
                                .p(px(12.))
                                .bg(rgb(p.bg))
                                .rounded_md()
                                .child(
                                    text(
                                        if d.files { &details } else { &bundle.manifest },
                                        12.,
                                        p.sub,
                                    )
                                    .line_height(px(19.))
                                    .flex_none(),
                                ),
                        )
                    })
            }))
    }
}
