use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SplitSettings {
    pub(crate) workspans: bool,
    pub(crate) locked: bool,
    pub(crate) markers: bool,
    pub(crate) full_border: bool,
    pub(crate) close_on_unsplit: bool,
    pub(crate) batch: bool,
    pub(crate) batch_vertical: bool,
    pub(crate) done_color: u32,
    pub(crate) failed_color: u32,
    pub(crate) attention_color: u32,
}

impl Default for SplitSettings {
    fn default() -> Self {
        Self {
            workspans: true,
            locked: false,
            markers: false,
            full_border: false,
            close_on_unsplit: false,
            batch: false,
            batch_vertical: false,
            done_color: 0x8fbf7f,
            failed_color: 0xf7768e,
            attention_color: 0xff9e64,
        }
    }
}

impl SplitSettings {
    pub(crate) fn unsplit_label(&self, lang: crate::model::Language) -> &'static str {
        if self.close_on_unsplit {
            lang.t("关闭当前窗格", "Close current pane")
        } else {
            lang.t("合并分屏", "Merge pane")
        }
    }

    pub(in crate::settings) fn valid(&self) -> bool {
        [self.done_color, self.failed_color, self.attention_color]
            .into_iter()
            .all(|color| color <= 0xffffff)
    }
}

fn marker_rgb(input: &str) -> Option<u32> {
    let raw = input.trim();
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

impl Workspace {
    fn edit_split_preference(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Self)) {
        if self.provider_writable(cx) {
            edit(self);
            self.save();
            cx.notify();
        }
    }

    fn split_choice(
        &self,
        id: &'static str,
        labels: [&'static str; 2],
        selected: bool,
        set: fn(&mut Self, bool),
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        row()
            .flex_none()
            .gap(px(2.))
            .p(px(3.))
            .rounded_lg()
            .bg(rgb(p.bg))
            .children(labels.into_iter().enumerate().map(|(i, label)| {
                let value = i == 1;
                p.button((id, i), label)
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .aria_selected(value == selected)
                    .rounded_md()
                    .bg(rgb(p.bg))
                    .text_color(rgb(p.sub))
                    .when(value == selected, |el| {
                        el.bg(rgb(p.active))
                            .border_color(rgb(p.primary))
                            .text_color(rgb(p.accent))
                    })
                    .when(value != selected, |el| {
                        el.on_click(cx.listener(move |ui, _, _, cx| {
                            ui.edit_split_preference(cx, |ui| set(ui, value))
                        }))
                    })
            }))
    }

    pub(super) fn split_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        let s = self.prefs.appearance.splits;
        let workspan_title = self.t("Workspan 工作区", "Workspan mode");
        let toggle = |id: &'static str,
                      title: &'static str,
                      description: &'static str,
                      on: bool,
                      set: fn(&mut SplitSettings, bool)| {
            self.term_row(title, description, p).child(
                self.preference_switch(
                    id,
                    on,
                    p,
                    move |ui, _| set(&mut ui.prefs.appearance.splits, !on),
                    cx,
                )
                .role(gpui::Role::Button)
                .aria_label(title)
                .aria_selected(on),
            )
        };
        col()
            .child(
                self.term_row(
                    workspan_title,
                    self.t(
                        "关闭后使用传统分屏。保留当前分屏，其他工作区的标签移入当前窗格。",
                        "Turning this off keeps the current splits and moves tabs from other workspaces to the focused pane.",
                    ),
                    p,
                )
                .child(
                    self.switch_view("workspan-mode", s.workspans, p)
                        .role(gpui::Role::Button)
                        .aria_label(workspan_title)
                        .aria_selected(s.workspans)
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if ui.provider_writable(cx) {
                                ui.set_workspan_mode(!ui.prefs.appearance.splits.workspans, cx);
                            }
                        })),
                ),
            )
            .child(
                self.term_row(self.t("工作区标签栏位置", "Workspace tab bar position"), "", p)
                    .child(self.split_choice(
                        "terminal-tab-position",
                        [self.t("顶部", "Top"), self.t("底部", "Bottom")],
                        self.prefs.workspace_layout.tabs_bottom,
                        |ui, value| ui.prefs.workspace_layout.tabs_bottom = value,
                        p,
                        cx,
                    )),
            )
            .child(toggle(
                "split-layout-lock",
                self.t("锁定终端布局", "Lock terminal layout"),
                self.t(
                    "锁定后无法切换 Workspan 模式、拖动标签或调整分屏。",
                    "Prevents switching Workspan mode, dragging tabs and resizing panes.",
                ),
                s.locked,
                |s, value| s.locked = value,
            ))
            .child(
                self.term_row(
                    self.t("取消分屏行为", "When unsplitting"),
                    self.t(
                        "将当前窗格的终端并入相邻窗格，或关闭当前窗格内的所有终端。",
                        "Move the terminals into an adjacent pane or close all terminals in the current pane.",
                    ),
                    p,
                )
                .child(self.split_choice(
                    "split-unsplit-action",
                    [self.t("合并到相邻窗格", "Merge"), self.t("关闭终端", "Close terminals")],
                    s.close_on_unsplit,
                    |ui, value| ui.prefs.appearance.splits.close_on_unsplit = value,
                    p,
                    cx,
                )),
            )
            .child(toggle(
                "split-batch",
                self.t("批量启动时分屏", "Split pane for batch launches"),
                self.t(
                    "启动分组时，将组内终端作为多个标签放在同一窗格。",
                    "When launching a group, open its terminals as tabs in one pane.",
                ),
                s.batch,
                |s, value| s.batch = value,
            ))
            .when(s.batch, |el| {
                el.child(
                    self.term_row(self.t("批量启动分屏方向", "Batch split direction"), "", p)
                        .child(self.split_choice(
                            "split-batch-direction",
                            [self.t("左右", "Horizontal"), self.t("上下", "Vertical")],
                            s.batch_vertical,
                            |ui, value| ui.prefs.appearance.splits.batch_vertical = value,
                            p,
                            cx,
                        )),
                )
            })
            .child(
                toggle(
                    "split-markers",
                    self.t("终端状态标记", "Terminal status markers"),
                    self.t(
                        "在分屏中标出焦点窗格，以及已完成、出错或等待审批的主会话。",
                        "Mark the focused pane and main sessions that finished, failed or need approval.",
                    ),
                    s.markers,
                    |s, value| s.markers = value,
                )
                .when(!s.markers, |row| row.border_b_0()),
            )
            .when(s.markers, |el| el.child(self.marker_settings(p, cx)))
    }

    fn marker_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        let s = self.prefs.appearance.splits;
        let defaults = SplitSettings::default();
        col()
            .child(
                self.term_row(
                    self.t("标记样式", "Marker style"),
                    self.t(
                        "点击色块选色，或粘贴 #RRGGBB。下方色值在当前终端背景上预览。",
                        "Choose a swatch or paste #RRGGBB. Previews use the terminal background.",
                    ),
                    p,
                )
                .child(self.split_choice(
                    "split-marker-style",
                    [
                        self.t("顶部标记", "Top marker"),
                        self.t("完整边框", "Full frame"),
                    ],
                    s.full_border,
                    |ui, value| ui.prefs.appearance.splits.full_border = value,
                    p,
                    cx,
                )),
            )
            .child(
                self.term_row(self.t("完成", "Completed"), "", p)
                    .child(self.marker_color(
                        "split-done",
                        s.done_color,
                        defaults.done_color,
                        |s, value| s.done_color = value,
                        p,
                        cx,
                    )),
            )
            .child(
                self.term_row(self.t("错误", "Error"), "", p)
                    .child(self.marker_color(
                        "split-failed",
                        s.failed_color,
                        defaults.failed_color,
                        |s, value| s.failed_color = value,
                        p,
                        cx,
                    )),
            )
            .child(
                self.term_row(self.t("等待审批", "Awaiting approval"), "", p)
                    .border_b_0()
                    .child(self.marker_color(
                        "split-attention",
                        s.attention_color,
                        defaults.attention_color,
                        |s, value| s.attention_color = value,
                        p,
                        cx,
                    )),
            )
    }

    fn marker_color(
        &self,
        id: &'static str,
        color: u32,
        default: u32,
        set: fn(&mut SplitSettings, u32),
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let change = move |ui: &mut Self, value: u32, cx: &mut Context<Self>| {
            if color != value {
                ui.edit_split_preference(cx, |ui| set(&mut ui.prefs.appearance.splits, value));
            }
        };
        let palette = self.prefs.appearance.terminal_palette(self.prefs.light);
        let full = self.prefs.appearance.splits.full_border;
        let preview = row()
            .id((id, 0usize))
            .role(gpui::Role::Button)
            .aria_label(self.t("复制颜色值", "Copy color"))
            .w(px(92.))
            .h(px(31.))
            .justify_center()
            .cursor_pointer()
            .rounded_md()
            .bg(rgb(palette.background))
            .when(full, |el| el.border_2())
            .when(!full, |el| el.border_t_2())
            .border_color(rgb(color))
            .child(text(format!("#{color:06X}"), 12., palette.foreground))
            .tooltip(p.tip(self.t("复制颜色值", "Copy color")))
            .on_click(cx.listener(move |ui, _, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(format!("#{color:06X}")));
                ui.show(ui.t("颜色值已复制", "Color copied"), cx);
            }));
        row()
            .flex_none()
            .gap(px(7.))
            .child(self.color_swatch(id, color, p, cx, change))
            .child(preview)
            .child(
                p.icon_button((id, 1usize), PASTE)
                    .role(gpui::Role::Button)
                    .aria_label(self.t("粘贴 #RRGGBB", "Paste #RRGGBB"))
                    .tooltip(p.tip(self.t("粘贴 #RRGGBB", "Paste #RRGGBB")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(value) = cx
                            .read_from_clipboard()
                            .and_then(|item| item.text())
                            .and_then(|value| marker_rgb(&value))
                        {
                            change(ui, value, cx);
                        } else {
                            ui.show(
                                ui.t(
                                    "请粘贴六位十六进制颜色，原色已保留",
                                    "Paste a six-digit hex color. Color unchanged.",
                                ),
                                cx,
                            );
                        }
                    })),
            )
            .child(
                p.button((id, 2usize), self.t("还原", "Reset"))
                    .tooltip(p.tip(format!("#{default:06X}")))
                    .when(color == default, |el| el.opacity(0.55))
                    .on_click(cx.listener(move |ui, _, _, cx| change(ui, default, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{SplitSettings, marker_rgb};
    use crate::model::{Language, Settings};

    #[test]
    fn unsplit_label_matches_the_configured_action() {
        let mut s = SplitSettings::default();
        assert_eq!(s.unsplit_label(Language::Chinese), "合并分屏");
        assert_eq!(s.unsplit_label(Language::English), "Merge pane");
        s.close_on_unsplit = true;
        assert_eq!(s.unsplit_label(Language::Chinese), "关闭当前窗格");
        assert_eq!(s.unsplit_label(Language::English), "Close current pane");
    }

    #[test]
    fn legacy_and_partial_split_settings_keep_existing_choices() -> anyhow::Result<()> {
        let old = Settings::from_bytes(
            br#"{"version":11,"workspace_layout":{"tabs_bottom":true},"appearance":{"terminal":{"expanded":[false,true,false]}}}"#,
        )?;
        assert!(old.workspace_layout.tabs_bottom);
        assert_eq!(old.appearance.terminal.expanded, [false, true, false]);
        assert!(!old.appearance.terminal.splits_expanded);
        let s = old.appearance.splits;
        assert!(s.workspans);
        assert!(!s.locked && !s.markers && !s.full_border);
        assert!(!s.close_on_unsplit && !s.batch && !s.batch_vertical);
        assert_eq!(
            [s.done_color, s.failed_color, s.attention_color],
            [0x8fbf7f, 0xf7768e, 0xff9e64]
        );
        let partial = Settings::from_bytes(
            br#"{"version":11,"appearance":{"splits":{"batch_vertical":true,"done_color":0}}}"#,
        )?;
        assert!(!partial.workspace_layout.tabs_bottom);
        assert_eq!(
            partial.appearance.splits,
            SplitSettings {
                batch_vertical: true,
                done_color: 0,
                ..s
            }
        );
        Ok(())
    }

    #[test]
    fn split_settings_survive_reload_and_failed_save() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let file = root.path().join("workspace.json");
        let mut prefs = Settings::load(&file)?;
        let custom = SplitSettings {
            workspans: false,
            locked: true,
            markers: true,
            full_border: true,
            close_on_unsplit: true,
            batch: true,
            batch_vertical: true,
            done_color: 0,
            failed_color: 0xabcdef,
            attention_color: 0xffffff,
        };
        prefs.workspace_layout.tabs_bottom = true;
        prefs.appearance.splits = custom;
        prefs.appearance.terminal.splits_expanded = true;
        prefs.save(&file)?;
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&file)?)?;
        assert_eq!(json["workspace_layout"]["tabs_bottom"], true);
        assert!(json["appearance"]["splits"].get("bottom").is_none());
        let mut loaded = Settings::load(&file)?;
        assert!(loaded.workspace_layout.tabs_bottom);
        assert_eq!(loaded.appearance.splits, custom);
        assert!(loaded.appearance.terminal.splits_expanded);
        loaded.appearance.splits.attention_color = 0x1000000;
        assert!(loaded.save(&file).is_err());
        assert_eq!(Settings::load(&file)?.appearance.splits, custom);
        Ok(())
    }

    #[test]
    fn rejects_out_of_range_marker_colors_even_when_disabled() -> anyhow::Result<()> {
        for key in ["done_color", "failed_color", "attention_color"] {
            let mut raw = serde_json::to_value(Settings::default())?;
            raw["appearance"]["splits"][key] = serde_json::json!(0x1000000);
            assert!(
                Settings::from_bytes(&serde_json::to_vec(&raw)?).is_err(),
                "{key}"
            );
        }
        Ok(())
    }

    #[test]
    fn pasted_marker_colors_require_six_hex_digits() {
        assert_eq!(marker_rgb(" #Aa02bF\r\n"), Some(0xaa02bf));
        assert_eq!(marker_rgb("000000"), Some(0));
        assert_eq!(marker_rgb("#FFFFFF"), Some(0xffffff));
        for raw in [
            "", "#fff", "+12345", "##abcdef", "#ff00gg", "12345678", "色值",
        ] {
            assert_eq!(marker_rgb(raw), None, "{raw}");
        }
    }
}
