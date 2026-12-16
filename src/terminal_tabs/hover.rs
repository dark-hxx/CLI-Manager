use super::*;
use crate::{model::Tool, workspace::Page};
use gpui::{Anchor, ClipboardItem, FontWeight, Role, Task, deferred};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Hover {
    target: Option<u64>,
    shown: bool,
    over_card: bool,
    timer: Option<Task<()>>,
}

fn preview_id(id: &str) -> String {
    if id.chars().count() <= 18 {
        return id.to_owned();
    }
    let start: String = id.chars().take(8).collect();
    let end = id.char_indices().rev().nth(5).unwrap().0;
    format!("{start}...{}", &id[end..])
}

impl Workspace {
    pub(super) fn hover_tab(&mut self, id: u64, inside: bool, card: bool, cx: &mut Context<Self>) {
        if inside {
            if self.menu.is_some() || self.confirm.is_some() || cx.has_active_drag() {
                return;
            }
            if self.tab_hover.target == Some(id) && self.tab_hover.shown {
                self.tab_hover.over_card = card;
                self.tab_hover.timer = None;
                return;
            }
            if card {
                return;
            }
            self.tab_hover = Hover {
                target: Some(id),
                ..Default::default()
            };
            cx.notify();
        } else if self.tab_hover.target != Some(id) || self.tab_hover.over_card != card {
            return;
        }
        self.tab_hover.timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(if inside { 260 } else { 320 }))
                .await;
            let _ = this.update(cx, |ui, cx| {
                if ui.tab_hover.target == Some(id) {
                    ui.tab_hover.shown = inside && !cx.has_active_drag() && ui.menu.is_none();
                    if !ui.tab_hover.shown {
                        ui.tab_hover.target = None;
                    }
                    cx.notify();
                }
            });
        }));
    }

    pub(crate) fn tab_hover_card(&self, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let layout = self.prefs.workspace_layout;
        if !self.tab_hover.shown
            || self.page != Page::Desk
            || layout.tabs_hidden
            || !self.prefs.appearance.terminal.tab_hover
            || self.tree_edit.is_some()
            || self.editor.is_some()
            || self.find.is_some()
            || self.confirm.is_some()
            || self.menu.is_some()
            || cx.has_active_drag()
        {
            return None;
        }
        let id = self.tab_hover.target?;
        let (index, tab) = self
            .tabs
            .iter()
            .filter(|t| !t.parked)
            .enumerate()
            .find(|(_, t)| t.id == id)?;
        let rect = self.tab_scroll.bounds_for_item(index)?;
        let x = rect.left() + self.tab_scroll.offset().x;
        let strip = self.tab_scroll.bounds();
        if x >= strip.right() || x + rect.size.width <= strip.left() {
            return None;
        }
        let (corner, y) = if layout.tabs_bottom {
            (Anchor::BottomLeft, rect.top() - px(6.))
        } else {
            (Anchor::TopLeft, rect.bottom() + px(6.))
        };
        let palette = self.prefs.appearance.terminal_palette(self.prefs.light);
        let fg = palette.foreground;
        let bg = mix(palette.background, fg, 5);
        let sub = mix(bg, fg, 68);
        let p = Theme {
            text: fg,
            sub,
            hover: mix(bg, fg, 13),
            ..Theme::new(self.prefs.light)
        };
        let project = self.prefs.project(tab.project)?;
        let path = tab
            .session()
            .map(|s| &s.cwd)
            .unwrap_or(&project.path)
            .display()
            .to_string();
        let native = self.agents.live_source(id);
        let session_id = native
            .map(|s| s.parent.clone())
            .or_else(|| tab.session().map(|s| s.id.to_string()));
        let cli = Tool::CLIS.contains(&tab.tool);
        let field = |glyph: &'static str,
                     label: &'static str,
                     value: String,
                     vendor: bool,
                     copy: Option<(&'static str, String)>| {
            row()
                .min_h(px(17.))
                .gap(px(6.))
                .child(
                    row()
                        .w(px(90.))
                        .flex_none()
                        .gap(px(5.))
                        .child(icon(glyph, 12., sub))
                        .child(text(label, 11., sub)),
                )
                .when(vendor, |r| r.child(crate::editor::tool_icon(tab.tool, p)))
                .child(
                    text(value, 12., fg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .when_some(copy, |r, (tip, data)| {
                    r.child(
                        p.icon_button(tip, COPY)
                            .size(px(20.))
                            .role(Role::Button)
                            .aria_label(tip)
                            .tooltip(p.tip(tip))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                cx.stop_propagation();
                                cx.write_to_clipboard(ClipboardItem::new_string(data.clone()));
                                ui.show(ui.t("已复制", "Copied"), cx);
                            })),
                    )
                })
        };
        let card = col()
            .id(("tab-hover", id))
            .occlude()
            .w(px(320.))
            .p(px(10.))
            .gap(px(4.))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(mix(bg, fg, 17)))
            .rounded(px(10.))
            .shadow_lg()
            .on_hover(cx.listener(move |ui, inside, _, cx| ui.hover_tab(id, *inside, true, cx)))
            .child(
                text(self.tab_title(tab), 13., fg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .mb(px(4.))
                    .truncate(),
            )
            .child(field(
                "M8 3l2 6 6 2-6 2-2 6-2-6-5-2 5-2Z M18 2v6 M15 5h6",
                "CLI",
                if cli {
                    self.prefs.tool_label(tab.tool).into()
                } else {
                    "—".into()
                },
                cli,
                None,
            ))
            .child(field(
                TERMINAL,
                "Shell",
                tab.shell_label.clone(),
                false,
                None,
            ))
            .child(field(
                FOLDER,
                self.t("项目", "Project"),
                project.name.clone(),
                false,
                None,
            ))
            .child(field(
                "M3 19V5h7l2 3h9v3 M3 19l3-8h16l-3 8Z",
                self.t("路径", "Path"),
                path.clone(),
                false,
                Some((self.t("复制路径", "Copy path"), path)),
            ))
            .when_some(tab.ssh.as_ref(), |r, host| {
                r.child(field(
                    TERMINAL,
                    self.t("SSH 主机", "SSH host"),
                    host.name.clone(),
                    false,
                    None,
                ))
            })
            .when_some(tab.provider.as_ref(), |r, name| {
                r.child(field(
                    BRANCH,
                    self.t("供应商", "Provider"),
                    name.clone(),
                    false,
                    None,
                ))
            })
            .child(field(
                "M10 3L6 21 M18 3l-4 18 M4 9h17 M3 15h17",
                "Session ID",
                session_id
                    .as_deref()
                    .map(preview_id)
                    .unwrap_or_else(|| "—".into()),
                false,
                session_id.map(|value| {
                    (
                        if native.is_some() {
                            self.t("复制 CLI 会话 ID", "Copy CLI session ID")
                        } else {
                            self.t("复制终端会话 ID", "Copy terminal session ID")
                        },
                        value,
                    )
                }),
            ));
        Some(
            deferred(
                anchored()
                    .anchor(corner)
                    .position(point(x.max(strip.left()), y))
                    .snap_to_window_with_margin(px(8.))
                    .child(card),
            )
            .into_any_element(),
        )
    }
}

#[test]
fn session_id_preview_only_shortens_long_values() {
    assert_eq!(preview_id("123456781234567890"), "123456781234567890");
    assert_eq!(
        preview_id("a22b283b-1234-1234-1234-aabbcc79b438"),
        "a22b283b...79b438"
    );
}
