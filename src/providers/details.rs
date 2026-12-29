use super::{Details, Layer, tabs_for};
use crate::{
    model::{Project, Provider, Tool},
    style::*,
    workspace::Workspace,
};
use gpui::{
    Div, FontWeight, ListHorizontalSizingBehavior, div, prelude::*, px, relative, rgb, rgba,
    uniform_list,
};

pub(super) fn card(p: Theme) -> Div {
    col()
        .gap(px(14.))
        .p(px(16.))
        .flex_none()
        .rounded_lg()
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.rail))
}

fn field(title: &'static str, value: impl Into<String>, p: Theme) -> Div {
    col()
        .gap(px(2.))
        .px(px(12.))
        .py(px(8.))
        .min_w_0()
        .rounded_md()
        .bg(rgb(p.bg))
        .child(text(title, 12., p.muted))
        .child(text(value, 14., p.text).line_height(px(20.)))
}

impl Workspace {
    fn provider_identity(&self, item: &Provider, p: Theme, cx: &Context<Self>) -> Div {
        let id = item.id;
        let tool = item.tool;
        col()
            .gap(px(12.))
            .child(
                col()
                    .gap(px(4.))
                    .child(
                        text(&item.name, 18., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .child(text(
                        format!(
                            "{}  ·  {}",
                            tool.label(),
                            match item.managed.as_ref() {
                                Some(config) if !config.category.trim().is_empty() =>
                                    config.category.as_str(),
                                Some(_) => self.t("未分类", "Uncategorized"),
                                None => self.t("已有配置引用", "Existing configuration"),
                            }
                        ),
                        13.,
                        p.muted,
                    )),
            )
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(
                        p.button("edit-reference", "")
                            .px(px(9.))
                            .bg(rgb(p.active))
                            .border_color(rgb(p.active))
                            .text_color(rgb(p.accent))
                            .child(icon(PEN, 14., p.accent))
                            .child(self.t("编辑", "Edit"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.start_provider_editor(tool, Some(id), cx)
                            })),
                    )
                    .child(
                        self.provider_delete(item, p, cx)
                            .w_auto()
                            .h(px(32.))
                            .gap(px(6.))
                            .px(px(9.))
                            .text_size(px(13.))
                            .text_color(rgb(p.red))
                            .child(self.t("删除", "Delete")),
                    )
                    .child(self.provider_status(item, p))
                    .when(item.managed.is_some(), |el| {
                        el.child(self.global_button(id, p, cx))
                    }),
            )
    }

    fn provider_info(&self, item: &Provider, linked: usize, p: Theme, cx: &Context<Self>) -> Div {
        let content = card(p).child(self.provider_identity(item, p, cx));
        let Some(config) = &item.managed else {
            let label = if item.tool == Tool::Codex {
                self.t("已有 Codex profile 名称", "Existing Codex profile")
            } else {
                self.t(
                    "已有 Claude Code 设置文件",
                    "Existing Claude Code settings file",
                )
            };
            return content.child(field(label, &item.target, p)).child(text(
                self.t(
                    "这是已有配置的引用。配置由 CLI 读取，CLI-Manager 不加载其中的内容。",
                    "This is a reference. The CLI reads it; CLI-Manager does not inspect its contents.",
                ),
                13.,
                p.muted,
            ));
        };
        let api_key = config.active_key().map_or_else(
            || self.t("未填写", "Not set").to_string(),
            |k| {
                format!(
                    "{}  ·  {} / {}",
                    k.label,
                    self.t("当前", "Active"),
                    config.keys.len()
                )
            },
        );
        let pair = |left: Div, right: Div| {
            row()
                .items_stretch()
                .gap(px(8.))
                .child(left.flex_1())
                .child(right.flex_1())
        };
        let common = if config.use_common {
            self.t("使用通用配置", "Use common settings")
        } else {
            self.t("仅专属配置", "Provider settings only")
        };
        let requested = config.request_model(item.tool, self.prefs.common(item.tool));
        let model = if requested.is_empty() {
            self.t("未设置", "Not set").to_owned()
        } else if !config.model.is_empty() && config.model != requested {
            format!("{} → {requested}", config.model)
        } else {
            requested
        };
        content.child(
            col()
                .gap(px(8.))
                .child(pair(
                    field(self.t("API 请求 URL", "API URL"), &config.base_url, p),
                    field(self.t("请求模型", "Request model"), model, p),
                ))
                .child(pair(
                    field(self.t("上游格式", "Protocol"), &config.protocol, p),
                    field(self.t("API 密钥", "API key"), api_key, p),
                ))
                .child(pair(
                    field(self.t("配置来源", "Configuration"), common, p),
                    field(self.t("关联项目", "Linked projects"), linked.to_string(), p),
                ))
                .when(!config.website.is_empty(), |el| {
                    el.child(field(self.t("官网地址", "Website"), &config.website, p))
                })
                .when(!config.notes.is_empty(), |el| {
                    el.child(field(self.t("备注", "Notes"), &config.notes, p))
                }),
        )
    }

    fn linked_projects(&self, linked: &[&Project], p: Theme) -> Div {
        card(p)
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        text(self.t("关联项目", "Linked projects"), 16., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(p.badge(linked.len().to_string())),
            )
            .when(linked.is_empty(), |el| {
                el.child(text(
                    self.t("暂无项目使用此引用。", "No projects use this reference."),
                    13.,
                    p.muted,
                ))
            })
            .children(linked.iter().map(|project| {
                row()
                    .gap(px(10.))
                    .p(px(10.))
                    .flex_none()
                    .rounded_md()
                    .bg(rgb(p.bg))
                    .child(icon(FOLDER, 16., p.muted))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(3.))
                            .child(text(&project.name, 14., p.text).truncate())
                            .child(text(project.path.display().to_string(), 12., p.muted)),
                    )
                    .when(
                        Some(project.id) == self.provider_target().map(|target| target.id),
                        |el| el.child(p.badge(self.t("目标项目", "Target project"))),
                    )
            }))
    }

    fn provider_preview(&self, item: &Provider, p: Theme, cx: &Context<Self>) -> Div {
        let content = card(p).child(self.provider_identity(item, p, cx));
        let layer = self.catalog.layer;
        let result = item.preview_layer(&self.prefs, layer);
        if item.managed.is_none() {
            let preview = result.map(|p| p.text).unwrap_or_else(|e| e);
            return content
                .child(field(self.t("供应商启动参数", "Provider launch arguments"), preview, p))
                .child(text(self.t(
                    "仅显示引用参数，不含项目的其他参数。外部文件和 profile 不在此处解析。",
                    "Only the reference arguments are shown. External files and profiles are not resolved here.",
                ),12., p.muted));
        }
        let codex = item.tool == Tool::Codex;
        let layers = [
            (Layer::Source, self.t("源文档", "Source")),
            (Layer::Common, self.t("类型通用", "Common")),
            (Layer::Provider, self.t("供应商配置", "Provider")),
            (Layer::Effective, self.t("生效配置", "Effective")),
            (Layer::Live, self.t("实时差异", "Live diff")),
        ];
        let uses_common = item.managed.as_ref().is_some_and(|m| m.use_common);
        let note = match layer {
            Layer::Source=>self.t("供应商原始配置，不含密钥。可在完整配置中单独编辑。","Source without credentials. Edit in Full config."),
            Layer::Live=>self.t("对比本机 CLI Home 和新会话覆盖项，不写入文件。","Local CLI Home vs. new session overrides. No files are written."),
            Layer::Common if !uses_common => self.t(
                "此供应商未启用通用配置，以下内容不生效。",
                "Common settings are not applied to this provider.",
            ),
            Layer::Common => self.t(
                "同一工具共享，专属配置中的同名字段优先。",
                "Shared by tool. Provider overrides take precedence.",
            ),
            Layer::Provider => self.t(
                "仅列出专属文档中的选项，地址、模型等由表单生成。",
                "Document overrides only. The form supplies the endpoint and model.",
            ),
            Layer::Effective if codex => self.t(
                "新会话使用下方 ID 和 API 密钥认证。从历史继续时保留原供应商 ID，地址与密钥仍取当前所选供应商。",
                "New sessions use the ID below and API key auth. History resumes retain the thread’s provider ID with the selected endpoint and key.",
            ),
            Layer::Effective => self.t(
                "按新会话的合并顺序生成，未发起网络请求。",
                "Merged as for a new session. No network request was made.",
            ),
        };
        let content = content
            .child(
                p.segmented()
                    .self_start()
                    .max_w_full()
                    .flex_wrap()
                    .children(layers.into_iter().map(|(choice, label)| {
                        p.segment(("preview-layer", choice as usize), label, choice == layer)
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.catalog.layer = choice;
                                if choice == Layer::Live {
                                    ui.refresh_live(cx)
                                }
                                cx.notify();
                            }))
                    })),
            )
            .child(text(note, 12., p.sub));
        if layer == Layer::Live {
            return content.child(self.live_panel(p, cx));
        }
        let projection = match result {
            Ok(v) => v,
            Err(e) => return content.child(text(e, 13., p.red)),
        };
        let content=content.when(projection.legacy_storage,|el|el.child(text(self.t(
            "已保留旧字段 disable_response_storage。Codex 0.177.4 不接受此启动参数，本次不传递。",
            "Legacy disable_response_storage is preserved in the source but omitted from launch: Codex 0.177.4 rejects it.",
        ),12.,p.accent)));
        let preview = projection.text;
        if preview.is_empty() {
            return content.child(text(
                self.t("此层暂无配置", "No settings in this layer"),
                13.,
                p.muted,
            ));
        }
        let lines: Vec<_> = preview.lines().map(str::to_owned).collect();
        let widest = lines
            .iter()
            .enumerate()
            .max_by_key(|(_, line)| line.chars().count())
            .map(|(i, _)| i);
        let height = (lines.len().clamp(3, 17) * 21) as f32;
        content
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        text(
                            if layer == Layer::Effective {
                                self.t("生效配置预览", "Effective configuration")
                            } else {
                                self.t("配置预览", "Configuration preview")
                            },
                            14.,
                            p.text,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(p.badge(if item.tool == Tool::Codex {
                        "TOML"
                    } else {
                        "JSON"
                    }))
                    .child(div().flex_1())
                    .child(p.badge(self.t("不显示密钥", "Key excluded"))),
            )
            .child(
                col()
                    .h(px(height))
                    .min_w_0()
                    .overflow_hidden()
                    .rounded_md()
                    .bg(rgb(0xffffff))
                    .child(
                        uniform_list(
                            format!("configuration-preview-{}-{}", item.id, layer as usize),
                            lines.len(),
                            move |range, _, _| {
                                range
                                    .map(|i| {
                                        row()
                                            .h(px(21.))
                                            .font_family(crate::platform::CODE_FONT)
                                            .child(
                                                text((i + 1).to_string(), 11., 0x08709b)
                                                    .text_right()
                                                    .w(px(42.))
                                                    .pr(px(10.))
                                                    .flex_none(),
                                            )
                                            .child(
                                                crate::files::code_text(
                                                    &lines[i],
                                                    0,
                                                    lines[i].clone(),
                                                )
                                                .whitespace_nowrap()
                                                .flex_none()
                                                .pr(px(14.)),
                                            )
                                    })
                                    .collect()
                            },
                        )
                        .with_horizontal_sizing_behavior(
                            ListHorizontalSizingBehavior::Unconstrained,
                        )
                        .with_width_from_item(widest)
                        .size_full(),
                    ),
            )
            .when(!projection.fields.is_empty(), |el| {
                el.child(
                    text(self.t("字段来源", "Field sources"), 14., p.text)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(col().gap(px(4.)).children(
                    projection.fields.into_iter().map(|(label, value, source)| {
                        row()
                            .gap(px(10.))
                            .rounded_md()
                            .bg(rgb(p.bg))
                            .px(px(10.))
                            .h(px(34.))
                            .child(text(label, 13., p.sub).w(px(132.)).flex_none())
                            .child(
                                text(if value.is_empty() { "—" } else { &value }, 13., p.text)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(p.badge(source).text_color(rgb(p.accent)))
                    }),
                ))
            })
            .child(text(
                self.t(
                    "只读预览，不代表 CLI 已启动或 API 已连通。",
                    "Read-only preview. This does not verify a CLI launch or API connection.",
                ),
                12.,
                p.muted,
            ))
    }

    fn provider_binding(&self, item: &Provider, tab: Details, p: Theme, cx: &Context<Self>) -> Div {
        let id = item.id;
        let tool = item.tool;
        let title = row()
            .gap(px(8.))
            .child(
                text(self.t("项目绑定", "Project binding"), 16., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_none(),
            )
            .when_some(self.provider_target(), |el, project| {
                el.child(icon(FOLDER, 15., p.muted))
                    .child(text(&project.name, 13., p.sub).min_w_0().truncate())
            });
        let enabled = self.prefs.provider_enabled(id);
        let can_bind = enabled && item.ready(self.prefs.common(tool));
        let help = if !enabled {
            self.t(
                "供应商已禁用。启用并补全配置后才能绑定项目。",
                "Provider disabled. Enable it and complete the settings before binding.",
            )
        } else if !can_bind {
            self.t(
                "供应商未就绪，请先编辑并补全配置，暂时不能绑定。",
                "Not ready to bind. Edit and complete the provider settings first.",
            )
        } else if self.provider_target().is_some() {
            self.t(
                "只影响目标项目新启动的会话。已运行的会话不会改变。",
                "New sessions in the target project only. Existing sessions stay unchanged.",
            )
        } else {
            self.t(
                "请先在工作台选择项目。",
                "Select a project in the workspace first.",
            )
        };
        card(p)
            .child(
                col()
                    .gap(px(4.))
                    .child(title)
                    .when_some(self.provider_target(), |el, target| {
                        let selected = self
                            .prefs
                            .provider(target, tool)
                            .map(|profile| profile.name.as_str())
                            .unwrap_or_else(|| self.t("CLI 默认配置", "CLI default"));
                        el.child(text(target.path.display().to_string(), 12., p.muted))
                            .child(text(
                                format!(
                                    "{} · {}: {selected}",
                                    tool.label(),
                                    self.t("当前绑定", "Binding")
                                ),
                                13.,
                                p.sub,
                            ))
                    })
                    .child(
                        text(
                            help,
                            12.,
                            if enabled && !can_bind { p.red } else { p.muted },
                        )
                        .line_height(px(18.)),
                    ),
            )
            .when_some(self.provider_target(), |el, project| {
                let project_id = project.id;
                let current = project.provider(tool) == Some(id);
                el.child(
                    row()
                        .gap(px(10.))
                        .when(tab != Details::Preview, |el| {
                            el.child(
                                p.button("preview-change", "")
                                    .bg(rgb(p.active))
                                    .border_color(rgb(p.active))
                                    .text_color(rgb(p.accent))
                                    .child(icon(TRANSFER, 14., p.accent))
                                    .child(self.t("配置预览", "Preview config"))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.choose_detail(id, Details::Preview, cx);
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(current || can_bind, |el| {
                            el.child(
                                p.primary("apply-provider")
                                    .h(px(32.))
                                    .text_size(px(13.))
                                    .child(icon(CHECK, 15., p.on_primary))
                                    .child(if current {
                                        self.follow_provider_label(tool)
                                    } else {
                                        self.t("绑定到目标项目", "Bind to project")
                                    })
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.bind_provider(
                                            project_id,
                                            tool,
                                            (!current).then_some(id),
                                            cx,
                                        );
                                    })),
                            )
                        }),
                )
            })
    }

    pub(crate) fn provider_details(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        if !self.in_catalog() {
            return None;
        }
        if self.catalog.access.dialog.is_some() {
            return self.access_dialog(p, cx);
        }
        let (id, tab) = self.catalog.detail?;
        let item = self.prefs.providers.iter().find(|entry| entry.id == id)?;
        let linked: Vec<_> = self
            .prefs
            .projects
            .iter()
            .filter(|project| project.provider(item.tool) == Some(id))
            .collect();
        let current = self
            .provider_target()
            .and_then(|project| project.provider(item.tool))
            == Some(id);
        let header = row()
            .gap(px(10.))
            .flex_none()
            .px(px(16.))
            .h(px(58.))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                text(&item.name, 17., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .truncate(),
            )
            .when(current, |el| el.child(self.current_tag(p)))
            .when(self.catalog.access.current(item.tool, id), |el| {
                el.child(self.current_badge(p))
            })
            .when(self.prefs.default_provider(item.tool) == Some(id), |el| {
                el.child(
                    p.badge(self.t("工作区默认", "Default"))
                        .bg(rgb(p.active))
                        .text_color(rgb(p.accent)),
                )
            })
            .child(div().flex_1())
            .when_some(self.message.as_ref(), |el, message| {
                el.child(text(message, 12., p.sub).min_w_0().truncate())
            })
            .child(self.provider_toggle(id, self.prefs.provider_in_use(id), p, cx))
            .child(
                p.icon_button("dismiss-provider", CROSS)
                    .tooltip(p.tip(self.t("关闭  Esc", "Close  Esc")))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.close_details(cx);
                        cx.notify();
                    })),
            );
        let tabs = row()
            .flex_none()
            .mx(px(16.))
            .border_b_1()
            .border_color(rgb(p.line))
            .children(
                tabs_for(item.managed.is_some())
                    .iter()
                    .copied()
                    .map(|option| {
                        let title = match option {
                            Details::Basic => self.t("基本信息", "Basic info"),
                            Details::Keys => self.t("API 密钥", "API keys"),
                            Details::Preview if item.managed.is_some() => {
                                self.t("生效配置", "Effective config")
                            }
                            Details::Preview => self.t("配置预览", "Configuration preview"),
                            Details::Full => self.t("完整配置", "Full config"),
                            Details::Projects => self.t("关联项目", "Linked projects"),
                        };
                        row()
                            .id(("provider-tab", option as usize))
                            .cursor_pointer()
                            .px(px(16.))
                            .h(px(36.))
                            .gap(px(8.))
                            .text_size(px(14.))
                            .text_color(rgb(p.text))
                            .when(option == tab, |el| {
                                el.border_b_2()
                                    .border_color(rgb(p.primary))
                                    .font_weight(FontWeight::MEDIUM)
                            })
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .child(title)
                            .when(option == Details::Keys, |el| {
                                el.child(
                                    p.badge(
                                        item.managed
                                            .as_ref()
                                            .map_or(0, |m| m.keys.len())
                                            .to_string(),
                                    ),
                                )
                            })
                            .when(option == Details::Projects, |el| {
                                el.child(p.badge(linked.len().to_string()))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.choose_detail(id, option, cx);
                            }))
                    }),
            );
        let body = col()
            .id(format!(
                "provider-details-{id}-{}-{}",
                tab as usize,
                self.catalog.key_dialog.is_some()
            ))
            .flex_1()
            .min_h_0()
            .px(px(16.))
            .py(px(12.))
            .gap(px(16.))
            .overflow_y_scroll()
            .child(match tab {
                Details::Basic => self
                    .provider_info(item, linked.len(), p, cx)
                    .when(item.managed.is_some() && !linked.is_empty(), |el| {
                        el.child(self.linked_projects(&linked, p))
                    }),
                Details::Full => self.document_panel(item, p, cx),
                Details::Keys => self.provider_keys(item, p, cx),
                Details::Preview => self.provider_preview(item, p, cx),
                Details::Projects => self.linked_projects(&linked, p),
            })
            .when(tab == Details::Basic, |el| {
                el.child(self.provider_binding(item, tab, p, cx))
            });
        let dialog = col()
            .occlude()
            .w(relative(0.94))
            .max_w(px(1100.))
            .h(relative(0.93))
            .max_h(px(920.))
            .rounded_xl()
            .shadow_lg()
            .overflow_hidden()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .child(header)
            .child(tabs)
            .child(body);
        Some(
            col()
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000099))
                .child(
                    div()
                        .id("provider-backdrop")
                        .absolute()
                        .inset_0()
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.close_details(cx);
                            cx.notify();
                        })),
                )
                .child(dialog),
        )
    }
}

#[test]
fn launch_preview_only_shows_the_selected_local_reference() {
    let preview = |tool, target: &str| {
        Provider {
            id: 1,
            name: "Existing".into(),
            tool,
            target: target.into(),
            managed: None,
        }
        .preview(&crate::model::Settings::default())
        .unwrap()
    };
    assert_eq!(preview(Tool::Codex, "work"), r#"codex --profile "work""#);
    assert_eq!(
        preview(Tool::Claude, r"C:\test data\团队.json"),
        r#"claude --settings "C:\test data\团队.json""#,
    );
}
