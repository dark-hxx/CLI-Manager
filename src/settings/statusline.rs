//! Native Codex fields and Claude command layouts have independent launch snapshots.
pub(crate) mod agy;
mod claude;
pub(crate) use claude::{ClaudeStatus, handle, prepare};
type Field = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    usize,
);
use super::{Appearance, Section, controls, terminal::preview_presets};
use crate::{
    find::Line,
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{
    ClipboardItem, Div, FontWeight, Keystroke, MouseButton, MouseDownEvent, Render, Window,
    anchored, point, prelude::*, px, rgb, rgba,
};
use serde::Deserialize;

// Persisted IDs: never reorder the original nine fields.
const LEGACY: usize = 9;
#[rustfmt::skip]
const FIELDS: [Field;29] = [
    ("model-with-reasoning","模型与推理等级","Model and reasoning","gpt-5.4 medium",10),
    ("current-dir","当前目录","Current directory",r"D:\work\CLI-Manager",11),
    ("git-branch","Git 分支","Git branch","main",3),
    ("context-remaining","剩余上下文","Context remaining","68%",13),
    ("context-used","已用上下文","Context used","32%",13),
    ("total-input-tokens","输入 Token","Input tokens","31.4K",13),
    ("total-output-tokens","输出 Token","Output tokens","6.8K",13),
    ("five-hour-limit","5 小时额度","5-hour limit","72%",14),
    ("weekly-limit","周额度","Weekly limit","64%",14),
    ("model","模型","Model","gpt-5.4",10),
    ("reasoning","推理等级","Reasoning level","medium",10),
    ("project-name","项目名称","Project name","CLI-Manager",11),
    ("hostname","主机名","Hostname","dev-machine",11),
    ("pull-request-number","PR 编号","Pull request","#123",3),
    ("branch-changes","分支变更","Branch changes","+12 -3",3),
    ("run-state","运行状态","Run state","Starting",5),
    ("permissions","权限模式","Permissions","Workspace",6),
    ("approval-mode","审批模式","Approval mode","on-request",6),
    ("codex-version","Codex 版本","Codex version","0.1.0",8),
    ("context-window-size","上下文窗口","Context window","258K",13),
    ("used-tokens","已用 Token","Used tokens","38.2K",13),
    ("thread-credits","会话 Credits","Thread credits","12.5",13),
    ("estimated-thread-cost","会话预估费用","Estimated thread cost","$0.42",13),
    ("thread-id","会话 ID","Thread ID","019f55fc-927f-70c2-b63b-49ec0d9272d3",8),
    ("fast-mode","快速模式","Fast mode","off",5),
    ("raw-output","原始输出模式","Raw output","off",5),
    ("thread-title","会话标题","Thread title","CLI-Manager",5),
    ("workspace-headline","工作区通知","Workspace headline","Review requested",5),
    ("task-progress","任务进度","Task progress","3/5",2),
];

pub(super) const CODEX_FIELDS: [&str; FIELDS.len()] = {
    let mut keys = [""; FIELDS.len()];
    let mut i = 0;
    while i < keys.len() {
        keys[i] = FIELDS[i].0;
        i += 1;
    }
    keys
};
const CATALOG: [usize; FIELDS.len()] = [
    9, 0, 10, 1, 11, 12, 2, 13, 14, 15, 16, 17, 3, 4, 7, 8, 18, 19, 20, 5, 6, 21, 22, 23, 24, 25,
    26, 27, 28,
];

pub(super) fn read_status<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Vec<(usize, bool)>, D::Error> {
    let mut fields = Vec::<(usize, bool)>::deserialize(d)?;
    if fields.len() == LEGACY {
        fields.extend((LEGACY..FIELDS.len()).map(|id| (id, false)));
    }
    Ok(fields)
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub(super) enum Target {
    Claude,
    Codex,
    Agy,
}

fn matching(query: &str, target: Target) -> impl Iterator<Item = usize> + use<> {
    let q = query.trim().to_lowercase();
    let definitions = match target {
        Target::Codex => &FIELDS[..],
        Target::Claude => claude::WIDGETS,
        Target::Agy => agy::WIDGETS,
    };
    (0..definitions.len())
        .map(move |i| {
            if target == Target::Codex {
                CATALOG[i]
            } else {
                i
            }
        })
        .filter(move |&id| {
            let (key, zh, en, ..) = definitions[id];
            key.contains(&q) || zh.to_lowercase().contains(&q) || en.to_lowercase().contains(&q)
        })
}

impl Appearance {
    fn selected_status(&self) -> Vec<usize> {
        self.status
            .iter()
            .filter_map(|&(i, on)| on.then_some(i))
            .collect()
    }
    fn set_status(&mut self, ids: &[usize]) {
        self.status = ids
            .iter()
            .map(|&i| (i, true))
            .chain(
                (0..FIELDS.len())
                    .filter(|i| !ids.contains(i))
                    .map(|i| (i, false)),
            )
            .collect();
    }
}

#[derive(Clone)]
struct Drag {
    target: Target,
    line: usize,
    id: usize,
    index: usize,
    theme: Theme,
    label: &'static str,
}
const GRIP: &str = "GripVertical";

impl Render for Drag {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme;
        anchored()
            .position(window.mouse_position())
            .offset(point(px(12.), px(16.)))
            .child(
                row()
                    .rounded_md()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.accent))
                    .p(px(9.))
                    .gap(px(7.))
                    .shadow_md()
                    .child(icon(GRIP, 16., p.sub))
                    .child(text(self.label, 13., p.text)),
            )
    }
}

impl Workspace {
    pub(super) fn status_tool(&self) -> Target {
        if self.preferences.editing_agy {
            Target::Agy
        } else if self.preferences.editing_codex {
            Target::Codex
        } else {
            Target::Claude
        }
    }
    fn status_active(&self) -> bool {
        self.page == Page::Settings && self.section == Section::Statusline
    }
    pub(crate) fn status_input(&mut self, input: &str, cx: &mut Context<Self>) -> bool {
        if !self.status_active() {
            return false;
        }
        if self.native_profile_input(input, cx) {
            return true;
        }
        if !self.preferences.searching_status {
            return false;
        }
        self.preferences.status_search.insert(input, 100);
        cx.notify();
        true
    }
    pub(crate) fn status_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if !self.status_active() {
            return false;
        }
        if self.native_profile_key(key, cx) {
            return true;
        }
        let k = key.key.as_str();
        if k == "escape" && self.preferences.dropdown == Some("status-theme") {
            self.preferences.dropdown = None;
            cx.notify();
            return true;
        }
        if k == "escape" && self.preferences.status_selected.take().is_some() {
            cx.notify();
            return true;
        }
        let m = key.modifiers;
        let ctrl = m.control && !m.alt && !m.shift;
        let target = self.status_tool();
        let line = &mut self.preferences.status_search;
        if ctrl && k == "f" || k == "tab" && !self.preferences.searching_status {
            self.preferences.dropdown = None;
            self.preferences.native.blur();
            self.preferences.searching_status = true;
            line.select_all();
        } else if self.preferences.searching_status {
            match k {
                "escape" => {
                    *line = Line::default();
                    self.preferences.searching_status = false;
                }
                "enter" => {
                    if let Some(id) = matching(&line.query, target).next() {
                        self.toggle_status(id, cx)
                    }
                }
                "tab" => self.preferences.searching_status = false,
                "a" if ctrl => line.select_all(),
                "v" if ctrl => self.paste(cx),
                "c" if ctrl && line.selected() => cx
                    .write_to_clipboard(ClipboardItem::new_string(line.selected_text().to_owned())),
                "left" | "right" | "home" | "end" | "delete" | "backspace" => line.edit(k),
                _ => return m.control,
            }
        } else {
            return k == "escape" && self.native_dismiss_escape(cx);
        }
        cx.notify();
        true
    }
    fn apply_status(&mut self, selected: &[usize], cx: &mut Context<Self>) {
        if !self.status_active() || !self.provider_writable(cx) {
            return;
        }
        let target = self.status_tool();
        let a = &mut self.prefs.appearance;
        let current = self.preferences.status_row;
        let other_non_empty = |lines: &[Vec<usize>; 3]| {
            lines
                .iter()
                .enumerate()
                .any(|(i, line)| i != current && !line.is_empty())
        };
        if selected.is_empty()
            && match target {
                Target::Codex => true,
                Target::Claude => !other_non_empty(&a.claude_status.lines),
                Target::Agy => !other_non_empty(&a.agy.lines),
            }
        {
            let msg = if target == Target::Agy {
                self.t(
                    "请至少保留一项，或切换为原生状态栏",
                    "Keep one item or switch to the native status line",
                )
            } else {
                self.t(
                    "请至少保留一项，或关闭自定义状态栏",
                    "Keep one item or turn off the custom status line",
                )
            };
            self.show(msg, cx);
            return;
        }
        match target {
            Target::Codex => a.set_status(selected),
            Target::Claude => {
                a.claude_status.lines[current] = selected.to_vec();
                if self
                    .preferences
                    .status_selected
                    .is_some_and(|id| !selected.contains(&id))
                {
                    self.preferences.status_selected = None;
                }
            }
            Target::Agy => {
                a.agy.lines[current] = selected.to_vec();
                if self
                    .preferences
                    .status_selected
                    .is_some_and(|id| !selected.contains(&id))
                {
                    self.preferences.status_selected = None;
                }
            }
        }
        self.save();
        cx.notify();
    }
    fn line_ids(&self) -> Vec<usize> {
        match self.status_tool() {
            Target::Codex => self.prefs.appearance.selected_status(),
            Target::Claude => {
                self.prefs.appearance.claude_status.lines[self.preferences.status_row].clone()
            }
            Target::Agy => self.prefs.appearance.agy.lines[self.preferences.status_row].clone(),
        }
    }
    fn toggle_status(&mut self, id: usize, cx: &mut Context<Self>) {
        let mut selected = self.line_ids();
        if selected.contains(&id) {
            selected.retain(|&v| v != id)
        } else {
            selected.push(id)
        }
        self.apply_status(&selected, cx)
    }
    fn move_status(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let mut ids = self.line_ids();
        let Some(a) = ids.iter().position(|&i| i == from) else {
            return;
        };
        let Some(b) = ids.iter().position(|&i| i == to) else {
            return;
        };
        if a != b {
            ids.remove(a);
            ids.insert(b, from);
            self.apply_status(&ids, cx);
        }
    }
    fn status_field(&self, id: usize) -> Field {
        match self.status_tool() {
            Target::Codex => FIELDS[id],
            Target::Claude => claude::WIDGETS[id],
            Target::Agy => agy::WIDGETS[id],
        }
    }
    fn status_label(&self, id: usize) -> &'static str {
        let (_, zh, en, ..) = self.status_field(id);
        self.t(zh, en)
    }
    pub(super) fn status_search_box(&self, p: Theme, cx: &Context<Self>) -> Div {
        let s = &self.preferences;
        let line = &s.status_search;
        let label = self.t("搜索状态栏组件", "Find component or ID  Ctrl+F");
        row()
            .gap(px(5.))
            .min_w_0()
            .flex_1()
            .child(
                row()
                    .id("status-search")
                    .min_w_0()
                    .flex_1()
                    .h(px(32.))
                    .cursor_text()
                    .when(s.searching_status, |el| {
                        el.child(self.line_field(line, label, p, cx))
                    })
                    .when(!s.searching_status, |el| {
                        el.px(px(9.))
                            .gap(px(7.))
                            .bg(rgb(p.bg))
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(p.line))
                            .hover(move |s| s.border_color(rgb(p.muted)))
                            .child(icon(SEARCH, 14., p.muted))
                            .child(
                                if line.query.is_empty() {
                                    text(label, 13., p.muted)
                                } else {
                                    text(&line.query, 13., p.text)
                                }
                                .truncate(),
                            )
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ui, e: &MouseDownEvent, win, cx| {
                            win.focus(&ui.focus, cx);
                            ui.preferences.native.blur();
                            if !ui.preferences.searching_status {
                                ui.preferences.status_search.press(e.position);
                            }
                            ui.preferences.searching_status = true;
                            ui.preedit.clear();
                            cx.notify();
                        }),
                    ),
            )
            .when(!line.query.is_empty(), |el| {
                el.child(
                    p.icon_button("status-clear", CROSS)
                        .tooltip(p.tip(self.t("清空搜索", "Clear search")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.preferences.status_search = Line::default();
                            ui.preferences.searching_status = true;
                            ui.preedit.clear();
                            cx.notify();
                        })),
                )
            })
    }
    fn status_preview(&self, ids: &[usize], p: Theme, cx: &Context<Self>) -> Div {
        let s = &self.preferences;
        let follow = self.t("跟随终端主题", "Follow terminal");
        let appearance = &self.prefs.appearance;
        let (name, colors) = s
            .status_theme
            .and_then(|id| preview_presets().nth(id))
            .unwrap_or_else(|| (follow, appearance.terminal_palette(self.prefs.light)));
        let width = s.status_width.unwrap_or(100);
        let step = |increase: bool| {
            let next = if increase {
                (width + 10).min(180)
            } else {
                (width - 10).max(60)
            };
            p.icon_button(
                if increase {
                    "status-wider"
                } else {
                    "status-narrower"
                },
                if increase { ADD } else { MINUS },
            )
            .when(next == width, |el| el.opacity(0.3).cursor_default())
            .when(next != width, |el| {
                el.on_click(cx.listener(move |ui, _, _, cx| {
                    ui.preferences.status_width = Some(next);
                    cx.notify();
                }))
            })
        };
        let open = s.dropdown == Some("status-theme");
        let themes = col()
            .relative()
            .w(px(190.))
            .flex_none()
            .child(
                p.button("status-theme", "")
                    .w_full()
                    .justify_between()
                    .child(text(name, 12., p.text).min_w_0().flex_1().truncate())
                    .child(icon(DOWN, 14., p.muted))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, _, _, cx| {
                            ui.preferences.dropdown = (!open).then_some("status-theme");
                            ui.preferences.native.blur();
                            ui.preferences.searching_status = false;
                            ui.preedit.clear();
                            cx.notify();
                        }),
                    ),
            )
            .when(open, |el| {
                let opts = std::iter::once((follow, appearance.terminal_palette(self.prefs.light)))
                    .chain(preview_presets());
                let menu = col()
                    .id("status-themes")
                    .w(px(230.))
                    .max_h(px(224.))
                    .p(px(5.))
                    .rounded_md()
                    .overflow_y_scroll()
                    .occlude()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                        ui.preferences.dropdown = None;
                        cx.notify();
                    }))
                    .children(opts.enumerate().map(|(index, (title, palette))| {
                        let chosen = index.checked_sub(1);
                        p.button(("status-preset", index), "")
                            .justify_start()
                            .border_0()
                            .child(
                                dot(palette.background)
                                    .border_1()
                                    .border_color(rgb(palette.foreground)),
                            )
                            .child(text(title, 12., p.text).min_w_0().flex_1().truncate())
                            .when(chosen == s.status_theme, |el| {
                                el.bg(rgb(p.active)).child(icon(CHECK, 14., p.accent))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.preferences.status_theme = chosen;
                                ui.preferences.dropdown = None;
                                cx.notify();
                            }))
                    }));
                el.child(controls::floating(menu))
            });
        let edge = rgba((colors.foreground << 8) | 0x31);
        col()
            .flex_none()
            .min_w_0()
            .rounded_lg()
            .border_1()
            .border_color(edge)
            .bg(rgb(colors.background))
            .child(
                row()
                    .h(px(52.))
                    .px(px(13.))
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(edge)
                    .child(icon("Activity", 16., colors.ansi[2]))
                    .child(
                        text(
                            self.t("实时预览 · 示例", "Live preview · sample"),
                            13.,
                            colors.foreground,
                        )
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(themes)
                    .child(
                        row()
                            .bg(rgb(p.panel))
                            .rounded_md()
                            .px(px(3.))
                            .h(px(32.))
                            .gap(px(3.))
                            .child(step(false))
                            .child(text(format!("{width} ch"), 12., p.text))
                            .child(step(true)),
                    ),
            )
            .child(
                row()
                    .id("status-line-preview")
                    .px(px(13.))
                    .min_w_0()
                    .min_h(px(44.))
                    .py(px(9.))
                    .overflow_x_scroll()
                    .child(
                        col()
                            .flex_none()
                            .w(px(width as f32 * 7.8))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_family(appearance.mono_font().to_owned())
                            .when(self.status_tool() == Target::Claude, |el| {
                                el.child(self.multiline_preview(Target::Claude, colors))
                            })
                            .when(self.status_tool() == Target::Agy, |el| {
                                let mode = appearance.agy.mode;
                                el.gap(px(4.))
                                    .when(mode != 1, |el| {
                                        el.child(text(
                                            self.t(
                                                "Antigravity CLI · 原生状态栏",
                                                "Antigravity CLI · native status",
                                            ),
                                            13.,
                                            colors.foreground,
                                        ))
                                    })
                                    .when(mode != 0, |el| {
                                        el.child(self.multiline_preview(Target::Agy, colors))
                                    })
                            })
                            .when(self.status_tool() == Target::Codex, |el| {
                                el.child(row().children(ids.iter().enumerate().map(
                                    |(idx, &id)| {
                                        let (_, _, _, sample, ink) = FIELDS[id];
                                        row()
                                            .flex_none()
                                            .when(idx > 0, |el| {
                                                el.child(text(" · ", 13., colors.ansi[8]))
                                            })
                                            .child(text(
                                                format!("{}: {sample}", self.status_label(id)),
                                                13.,
                                                colors.ansi[ink],
                                            ))
                                    },
                                )))
                            }),
                    ),
            )
    }

    fn status_selected(&self, ids: &[usize], p: Theme, cx: &Context<Self>) -> Div {
        col()
            .min_w_0()
            .gap(px(10.))
            .child(
                row()
                    .h(px(32.))
                    .gap(px(8.))
                    .child(
                        text(self.t("已选组件", "Selected"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(p.badge(ids.len().to_string())),
            )
            .child(
                col()
                    .id("status-list")
                    .gap(px(6.))
                    .max_h(px(500.))
                    .overflow_y_scroll()
                    .children(ids.iter().enumerate().map(|(index, &id)| {
                        let label = self.status_label(id);
                        let arrow = |up: bool| {
                            let next = if up {
                                index.checked_sub(1).map(|n| ids[n])
                            } else {
                                ids.get(index + 1).copied()
                            };
                            let tip = if up {
                                self.t("上移", "Move up")
                            } else {
                                self.t("下移", "Move down")
                            };
                            p.icon_button(
                                (if up { "status-up" } else { "status-down" }, id),
                                if up { "ChevronUp" } else { DOWN },
                            )
                            .when(next.is_none(), |el| el.opacity(0.25).cursor_default())
                            .when_some(next, |el, target| {
                                el.tooltip(p.tip(tip)).on_click(
                                    cx.listener(move |ui, _, _, cx| ui.move_status(id, target, cx)),
                                )
                            })
                        };
                        let target = self.status_tool();
                        let show_ink = target == Target::Claude
                            || (target == Target::Agy && self.prefs.appearance.agy.color);
                        let drag = Drag {
                            target,
                            line: self.preferences.status_row,
                            id,
                            index,
                            theme: p,
                            label,
                        };
                        row()
                            .id(("selected-status", id))
                            .flex_none()
                            .gap(px(4.))
                            .rounded_md()
                            .bg(rgb(p.rail))
                            .border_1()
                            .border_color(rgb(p.line))
                            .h(px(54.))
                            .px(px(7.))
                            .drag_over::<Drag>(move |s, drag, _, _| {
                                if drag.id == id {
                                    return s;
                                }
                                let active = s.bg(rgb(p.active)).border_color(rgb(p.accent));
                                if drag.index < index {
                                    active.border_b_2()
                                } else {
                                    active.border_t_2()
                                }
                            })
                            .on_drop(cx.listener(move |ui, drag: &Drag, _, cx| {
                                if drag.target == ui.status_tool()
                                    && drag.line == ui.preferences.status_row
                                {
                                    ui.move_status(drag.id, id, cx)
                                }
                            }))
                            .child(
                                row()
                                    .id(("status-grip", id))
                                    .w(px(20.))
                                    .h(px(40.))
                                    .justify_center()
                                    .flex_none()
                                    .rounded_md()
                                    .child(icon(GRIP, 16., p.muted))
                                    .cursor(gpui::CursorStyle::OpenHand)
                                    .hover(move |s| s.bg(rgb(p.hover)))
                                    .on_drag(drag, |it, _, _, cx| cx.new(|_| it.clone())),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(text(label, 13., p.text).truncate())
                                    .child(text(self.status_field(id).0, 11., p.muted).truncate()),
                            )
                            .when(show_ink, |el| el.child(self.ink_button(id, p, cx)))
                            .child(arrow(true))
                            .child(arrow(false))
                            .child(
                                p.icon_button(("status-remove", id), CROSS)
                                    .tooltip(p.tip(self.t("移除", "Remove")))
                                    .on_click(
                                        cx.listener(move |ui, _, _, cx| ui.toggle_status(id, cx)),
                                    ),
                            )
                    })),
            )
    }

    fn status_available(
        &self,
        ids: &[usize],
        two_columns: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let results =
            matching(&self.preferences.status_search.query, self.status_tool()).collect::<Vec<_>>();
        col()
            .min_w_0()
            .gap(px(10.))
            .child(
                row().gap(px(10.)).h(px(32.)).child(
                    text(self.t("可用组件", "Available"), 14., p.text)
                        .font_weight(FontWeight::SEMIBOLD),
                ),
            )
            .child(
                col()
                    .id(("status-choices", results.len()))
                    .gap(px(6.))
                    .max_h(px(500.))
                    .overflow_y_scroll()
                    .when(results.is_empty(), |el| {
                        el.child(
                            text(
                                self.t("没有匹配的组件", "No matching components"),
                                13.,
                                p.muted,
                            )
                            .mt(px(14.)),
                        )
                    })
                    .children(
                        results
                            .chunks(if two_columns { 2 } else { 1 })
                            .map(|items| {
                                row()
                                    .gap(px(8.))
                                    .flex_none()
                                    .children(items.iter().map(|&id| {
                                        let selected = ids.contains(&id);
                                        let ink = if selected { p.green } else { p.sub };
                                        row()
                                            .id(("status-entry", id))
                                            .flex_1()
                                            .min_w_0()
                                            .rounded_md()
                                            .h(px(34.))
                                            .px(px(10.))
                                            .gap(px(5.))
                                            .when(selected, |el| el.bg(rgba((p.green << 8) | 0x19)))
                                            .cursor_pointer()
                                            .hover(move |s| s.bg(rgb(p.hover)))
                                            .tooltip(p.tip(format!(
                                                "{} · {}",
                                                self.status_label(id),
                                                self.status_field(id).0
                                            )))
                                            .child(
                                                text(self.status_label(id), 13., ink)
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate(),
                                            )
                                            .child(icon(
                                                if selected { CHECK } else { ADD },
                                                14.,
                                                ink,
                                            ))
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                ui.toggle_status(id, cx)
                                            }))
                                    }))
                                    .when(two_columns && items.len() == 1, |el| {
                                        el.child(col().flex_1())
                                    })
                            }),
                    ),
            )
    }

    pub(super) fn statusline_settings(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let ids = self.line_ids();
        let codex = self.preferences.editing_codex;
        let agy = self.preferences.editing_agy;
        let tools = [
            crate::model::Tool::Claude,
            crate::model::Tool::Codex,
            crate::model::Tool::Agy,
        ];
        let switcher = row()
            .flex_none()
            .p(px(14.))
            .bg(rgb(p.panel))
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .child(
                p.segmented()
                    .flex_shrink_1()
                    .min_w_0()
                    .flex_wrap()
                    .children(tools.into_iter().enumerate().map(|(i, tool)| {
                        let active = if agy { i == 2 } else { i == usize::from(codex) };
                        let name = ["Claude Code", "Codex", "Antigravity CLI"][i];
                        p.segment(("status-tool", i), "", active)
                            .aria_label(name)
                            .h(px(32.))
                            .gap(px(7.))
                            .text_size(gpui::rems(13. / 16.))
                            .child(crate::editor::tool_icon(tool, p))
                            .child(name)
                            .when(width >= 640. && i < 2, |e| {
                                e.child(
                                    p.badge(if i == 0 {
                                        self.t("内置", "Built-in")
                                    } else {
                                        self.t("原生", "Native")
                                    })
                                    .text_color(rgb(if i == 0 { p.accent } else { p.green })),
                                )
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if !active {
                                    ui.preferences.editing_agy = i == 2;
                                    ui.preferences.editing_codex = i == 1;
                                    ui.preferences.searching_status = false;
                                    ui.preferences.status_search = Line::default();
                                    ui.preferences.status_row = 0;
                                    ui.preferences.status_selected = None;
                                    ui.preferences.dropdown = None;
                                    ui.preferences.native.clear_review();
                                    ui.preedit.clear();
                                    cx.notify();
                                }
                            }))
                    })),
            );
        let page = col()
            .flex_none()
            .gap(px(22.))
            .child(switcher)
            .child(self.status_target(p, cx));
        let wide = width >= 765.;
        let selected = self.status_selected(&ids, p, cx);
        let available = self.status_available(&ids, !wide || width >= 845., p, cx);
        let header = if agy {
            let names = [
                self.t("原生", "Native"),
                self.t("自定义", "Custom"),
                self.t("叠加原生", "Stacked"),
            ];
            row()
                .gap(px(9.))
                .min_w_0()
                .flex_wrap()
                .child(
                    p.segmented()
                        .children(names.into_iter().enumerate().map(|(i, name)| {
                            p.segment(("agy-mode", i), name, i == a.agy.mode)
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if ui.provider_writable(cx) {
                                        ui.prefs.appearance.agy.mode = i;
                                        ui.save();
                                        cx.notify();
                                    }
                                }))
                        })),
                )
                .child(row().flex_1())
                .child(
                    p.button("reset-status", self.t("还原默认", "Reset"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if ui.provider_writable(cx) {
                                let cfg = &mut ui.prefs.appearance.agy;
                                *cfg = agy::Layout {
                                    mode: cfg.mode,
                                    ..Default::default()
                                };
                                ui.preferences.status_row = 0;
                                ui.preferences.status_selected = None;
                                ui.save();
                                cx.notify();
                            }
                        })),
                )
        } else {
            row()
                .gap(px(9.))
                .min_w_0()
                .child(
                    text(
                        self.t("新建本机会话覆盖", "Override new local sessions"),
                        13.,
                        p.sub,
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate(),
                )
                .child(
                    p.button("reset-status", self.t("还原默认", "Reset"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if ui.preferences.editing_codex {
                                ui.apply_status(&Appearance::default().selected_status(), cx);
                            } else if ui.provider_writable(cx) {
                                let cfg = &mut ui.prefs.appearance.claude_status;
                                *cfg = ClaudeStatus {
                                    enabled: cfg.enabled,
                                    ..Default::default()
                                };
                                ui.preferences.status_row = 0;
                                ui.preferences.status_selected = None;
                                ui.save();
                                cx.notify();
                            }
                        })),
                )
                .child(self.preference_switch(
                    "status-enabled",
                    if codex {
                        a.status_enabled
                    } else {
                        a.claude_status.enabled
                    },
                    p,
                    |ui, _| {
                        let flag = if ui.preferences.editing_codex {
                            &mut ui.prefs.appearance.status_enabled
                        } else {
                            &mut ui.prefs.appearance.claude_status.enabled
                        };
                        *flag = !*flag;
                    },
                    cx,
                ))
        };
        page.child(
            col()
                .min_w_0()
                .flex_none()
                .gap(px(14.))
                .rounded_lg()
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(p.line))
                .p(px(16.))
                .child(header)
                .child(self.status_preview(&ids, p, cx))
                .when(!codex, |el| el.child(self.multiline_rows(p, cx)))
                .child(if wide {
                    row()
                        .items_start()
                        .gap(px(16.))
                        .child(selected.w(px(326.)).flex_none())
                        .child(available.flex_1())
                } else {
                    col().gap(px(14.)).child(selected).child(available)
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;
    #[test]
    fn legacy_status_keeps_order_and_launching_fields() -> anyhow::Result<()> {
        let mut old = (0..9).map(|i| (i, i < 2)).collect::<Vec<_>>();
        old.swap(0, 1);
        let mut a: Appearance =
            serde_json::from_value(serde_json::json!({"status":old,"status_enabled":true}))?;
        assert!(a.valid());
        assert_eq!(
            a.status_line(Tool::Codex).as_deref(),
            Some("tui.status_line=['current-dir','model-with-reasoning']")
        );
        a.set_status(&[17, 14, 23]);
        let b: Appearance = serde_json::from_slice(&serde_json::to_vec(&a)?)?;
        assert!(b.valid());
        assert_eq!(
            b.status_line(Tool::Codex).as_deref(),
            Some("tui.status_line=['approval-mode','branch-changes','thread-id']")
        );
        assert_eq!(b.status_line(Tool::Claude), None);
        Ok(())
    }
    #[test]
    fn catalog_search_matches_keys_and_both_languages() {
        let mut all = matching("", Target::Codex).collect::<Vec<_>>();
        all.sort_unstable();
        assert_eq!(all, (0..FIELDS.len()).collect::<Vec<_>>());
        for query in ["PR 编号", "pull-request", " PULL Request "] {
            assert_eq!(matching(query, Target::Codex).collect::<Vec<_>>(), [13]);
        }
        let mut agy_all = matching("", Target::Agy).collect::<Vec<_>>();
        agy_all.sort_unstable();
        assert_eq!(agy_all, (0..agy::WIDGETS.len()).collect::<Vec<_>>());
        for query in ["模型额度", "quota-reset", "沙箱"] {
            assert!(matching(query, Target::Agy).next().is_some());
        }
    }
}
