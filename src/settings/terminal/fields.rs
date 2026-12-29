use super::*;
use gpui::{ClipboardItem, Keystroke, MouseButton, MouseDownEvent, canvas};
use std::{cell::Cell, rc::Rc};

const TRACK: f32 = 110.;
fn scrollback_at(offset: f32) -> usize {
    1000 + 1000 * ((offset / TRACK).clamp(0., 1.) * 49.).round() as usize
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub(super) enum Field {
    Search,
    ShellName,
    ShellPath,
    Foreground,
    Cursor,
    Background,
    History,
}

fn hex(s: &str) -> Option<u32> {
    let raw = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if raw.len() != 6 || !raw.bytes().all(|x| x.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(raw, 16).ok()
}

impl Field {
    fn color(self, palette: &mut TerminalPalette) -> &mut u32 {
        match self {
            Self::Foreground => &mut palette.foreground,
            Self::Cursor => &mut palette.cursor,
            Self::Background => &mut palette.background,
            _ => unreachable!(),
        }
    }
    fn option(self, style: &mut TerminalStyle) -> &mut Option<u32> {
        match self {
            Self::Foreground => &mut style.foreground,
            Self::Cursor => &mut style.cursor,
            Self::Background => &mut style.background,
            _ => unreachable!(),
        }
    }
}

impl EditState {
    fn line(&mut self) -> &mut Line {
        match self.field {
            Some(Field::Search) => &mut self.filter,
            Some(Field::ShellName) => &mut self.shell_name,
            Some(Field::ShellPath) => &mut self.shell_path,
            _ => &mut self.draft,
        }
    }
}

impl Workspace {
    fn current_field(&self) -> Option<Field> {
        if self.page == Page::Settings && self.section == Section::Terminal {
            self.preferences.terminal_edit.field
        } else {
            None
        }
    }

    fn finish_field(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(field) = self.preferences.terminal_edit.field.take() else {
            return;
        };
        self.preedit.clear();
        cx.notify();
        if !save || matches!(field, Field::Search | Field::ShellName | Field::ShellPath) {
            return;
        }
        let value = self.preferences.terminal_edit.draft.query.trim();
        if field == Field::History {
            if let Ok(lines) = value.parse::<usize>()
                && (1000..=50000).contains(&lines)
            {
                if lines != self.prefs.appearance.terminal.scrollback {
                    self.edit_style(cx, |s| s.scrollback = lines);
                }
            } else {
                self.show(
                    self.t("回滚行数应为 1000–50000", "Expected 1000–50000 rows"),
                    cx,
                );
            }
        } else {
            let color = hex(value);
            if color.is_some() || value.is_empty() {
                // 点击查看后直接失焦不能把主题色冻结为自定义色。
                let mut palette = self.prefs.appearance.terminal_palette(self.prefs.light);
                if color == Some(*field.color(&mut palette)) {
                    return;
                }
                self.edit_style(cx, |s| *field.option(s) = color);
            } else {
                self.show(
                    self.t(
                        "格式应为 #RRGGBB，未更改颜色",
                        "Use #RRGGBB. Color unchanged.",
                    ),
                    cx,
                );
            }
        }
    }

    pub(crate) fn terminal_theme_insert(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.current_field() else {
            return false;
        };
        let lang = self.lang();
        let edit = &mut self.preferences.terminal_edit;
        if matches!(f, Field::ShellName | Field::ShellPath) {
            if text.chars().any(char::is_control) {
                edit.shell_error = Some(
                    lang.t("请只输入一行名称或路径", "Enter a single-line name or path")
                        .into(),
                );
                cx.notify();
                return true;
            }
            edit.shell_error = None;
        }
        edit.line().insert(
            text,
            match f {
                Field::Search => 64,
                Field::ShellName => 49,
                Field::ShellPath => 1025,
                _ => 12,
            },
        );
        cx.notify();
        true
    }

    pub(crate) fn terminal_theme_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(f) = self.current_field() else {
            return false;
        };
        if matches!(f, Field::ShellName | Field::ShellPath)
            && matches!(key.key.as_str(), "backspace" | "delete")
        {
            self.preferences.terminal_edit.shell_error = None;
        }
        let line = self.preferences.terminal_edit.line();
        let ctrl = key.modifiers.control;
        match key.key.as_str() {
            "v" if ctrl => self.paste(cx),
            "c" if ctrl && line.selected() => {
                cx.write_to_clipboard(ClipboardItem::new_string(line.selected_text().to_owned()))
            }
            "a" if ctrl => line.select_all(),
            "escape" if f == Field::Search && !line.query.is_empty() => *line = Line::default(),
            "escape" => self.finish_field(false, cx),
            "tab" if matches!(f, Field::ShellName | Field::ShellPath) => {
                self.preedit.clear();
                self.preferences.terminal_edit.field = Some(if f == Field::ShellName {
                    Field::ShellPath
                } else {
                    Field::ShellName
                });
            }
            "enter" if f == Field::ShellName => {
                self.preedit.clear();
                self.preferences.terminal_edit.field = Some(Field::ShellPath);
            }
            "enter" if f == Field::ShellPath => {
                self.finish_field(false, cx);
                self.submit_shell(cx);
            }
            "enter" | "tab" => self.finish_field(true, cx),
            name @ ("backspace" | "delete" | "left" | "right" | "home" | "end") => line.edit(name),
            _ => return ctrl || key.modifiers.alt,
        }
        cx.notify();
        true
    }

    pub(super) fn entry(
        &self,
        f: Field,
        value: String,
        placeholder: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let active = self.current_field() == Some(f);
        let edit = &self.preferences.terminal_edit;
        let line = match f {
            Field::Search => &edit.filter,
            Field::ShellName => &edit.shell_name,
            Field::ShellPath => &edit.shell_path,
            _ => &edit.draft,
        };
        let display = if value.is_empty() {
            placeholder.to_owned()
        } else {
            value.clone()
        };
        let editor = row()
            .id(("term-entry", f as usize))
            .h(px(31.))
            .min_w_0()
            .flex_1()
            .cursor_text()
            .when(active, |el| {
                el.child(self.line_field(line, placeholder, p, cx))
                    .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                        if ui.current_field() == Some(f) {
                            ui.finish_field(true, cx)
                        }
                    }))
            })
            .when(!active, |el| {
                el.bg(rgb(p.bg))
                    .border_1()
                    .border_color(rgb(p.line))
                    .px(px(9.))
                    .rounded_md()
                    .child(
                        text(
                            display,
                            13.,
                            if value.is_empty() { p.muted } else { p.text },
                        )
                        .truncate(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                            window.focus(&ui.focus, cx);
                            ui.preedit.clear();
                            ui.preferences.dropdown = None;
                            ui.preferences.controls.blur();
                            ui.catalog.shell_choice = None;
                            let edit = &mut ui.preferences.terminal_edit;
                            edit.field = Some(f);
                            if !matches!(f, Field::Search | Field::ShellName | Field::ShellPath) {
                                edit.draft = Line::from_text(value.clone());
                            }
                            edit.line().press(e.position);
                            cx.notify();
                        }),
                    )
            });
        row().flex_1().min_w_0().child(editor)
    }

    pub(super) fn theme_search(&self, p: Theme, cx: &Context<Self>) -> Div {
        let query = self.preferences.terminal_edit.filter.query.clone();
        row()
            .w(px(210.))
            .gap(px(4.))
            .child(icon(SEARCH, 14., p.muted))
            .child(self.entry(
                Field::Search,
                query.clone(),
                self.t("搜索主题…", "Search themes…"),
                p,
                cx,
            ))
            .when(!query.is_empty(), |el| {
                el.child(
                    p.icon_button("clear-term-search", CROSS)
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.preferences.terminal_edit.filter = Line::default();
                            cx.notify();
                        })),
                )
            })
    }

    pub(super) fn preview_custom_color(&self, palette: &mut TerminalPalette) {
        if let Some(f @ (Field::Foreground | Field::Background | Field::Cursor)) =
            self.current_field()
            && let Some(color) = hex(&self.preferences.terminal_edit.draft.query)
        {
            *f.color(palette) = color;
        }
    }

    pub(super) fn color_control(&self, f: Field, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let mut palette = a.terminal_palette(self.prefs.light);
        let current = *f.color(&mut palette);
        self.preview_custom_color(&mut palette);
        let color = *f.color(&mut palette);
        let (title, swatch_id, custom) = match f {
            Field::Foreground => (
                self.t("终端文字颜色", "Text color"),
                "foreground-chip",
                a.terminal.foreground,
            ),
            Field::Cursor => (
                self.t("光标颜色", "Cursor color"),
                "cursor-chip",
                a.terminal.cursor,
            ),
            _ => (
                self.t("终端背景颜色", "Background color"),
                "background-chip",
                a.terminal.background,
            ),
        };
        let custom = custom.is_some();
        let draft = self.preferences.terminal_edit.draft.query.trim();
        let invalid = self.current_field() == Some(f) && !draft.is_empty() && hex(draft).is_none();
        let description = if invalid {
            self.t("请输入六位十六进制颜色", "Use six hexadecimal digits")
        } else if custom {
            self.t(
                "自定义 · 清空可随主题变化",
                "Custom · Clear to follow the theme",
            )
        } else {
            self.t("跟随主题 · 可输入 #RRGGBB", "Theme default · Enter #RRGGBB")
        };
        self.term_row(title, description, p).child(
            row()
                .w(px(240.))
                .gap(px(7.))
                .flex_none()
                .child(
                    self.color_swatch(swatch_id, color, p, cx, move |ui, value, cx| {
                        ui.edit_style(cx, |style| *f.option(style) = Some(value))
                    }),
                )
                .child(self.entry(f, format!("#{current:06X}"), "#RRGGBB", p, cx))
                .child(
                    p.button(("clear-term-color", f as usize), self.t("还原", "Reset"))
                        .h(px(29.))
                        .text_size(px(12.))
                        .when(!custom, |e| e.opacity(0.55))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.edit_style(cx, |s| *f.option(s) = None)
                        })),
                ),
        )
    }

    pub(crate) fn scrollback_drag(&mut self, x: f32, cx: &mut Context<Self>) {
        if let Some((start, value)) = &mut self.preferences.terminal_edit.scrollback_drag {
            let next = scrollback_at(x - *start);
            if *value != next {
                *value = next;
                cx.notify();
            }
        }
    }

    pub(crate) fn scrollback_release(&mut self, cx: &mut Context<Self>) {
        if let Some((_, rows)) = self.preferences.terminal_edit.scrollback_drag.take()
            && rows != self.prefs.appearance.terminal.scrollback
        {
            self.edit_style(cx, |s| s.scrollback = rows);
        }
    }

    pub(super) fn scrollback_control(&self, p: Theme, cx: &Context<Self>) -> Div {
        let rows = self
            .preferences
            .terminal_edit
            .scrollback_drag
            .map_or(self.prefs.appearance.terminal.scrollback, |(_, value)| {
                value
            });
        let pos = TRACK * (rows - 1000) as f32 / 49000.;
        let bounds = Rc::new(Cell::new(0.));
        let layout = bounds.clone();
        let track = canvas(
            move |b, _, _| layout.set(f32::from(b.left())),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let slider = row()
            .id("term-scrollback-track")
            .cursor_pointer()
            .relative()
            .h(px(32.))
            .w(px(TRACK))
            .flex_none()
            .child(track)
            .child(
                row()
                    .w_full()
                    .h(px(8.))
                    .bg(rgb(p.line))
                    .rounded_full()
                    .child(div().w(px(pos)).h_full().bg(rgb(p.primary)).rounded_full()),
            )
            .child(
                div()
                    .absolute()
                    .left(px(pos - 8.))
                    .size(px(16.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(p.primary))
                    .border_4()
                    .border_color(rgb(0xffffff)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, _, cx| {
                    ui.preferences.terminal_edit.scrollback_drag = Some((bounds.get(), rows));
                    ui.scrollback_drag(e.position.x.into(), cx);
                    cx.stop_propagation();
                }),
            );
        let help = if self.prefs.appearance.low_memory {
            self.t(
                "低内存模式优先：新终端固定 1000 行。",
                "Low memory mode overrides this with 1000 rows.",
            )
        } else {
            self.t(
                "作用于新终端；1000–50000 行，行数越多占用越高。",
                "New terminals only; 1000–50000 rows. Higher limits use more memory.",
            )
        };
        self.term_row(self.t("终端回滚行数", "Scrollback rows"), help, p)
            .child(
                row()
                    .w(px(240.))
                    .gap(px(12.))
                    .flex_none()
                    .child(slider)
                    .child(row().w(px(74.)).flex_none().child(self.entry(
                        Field::History,
                        rows.to_string(),
                        "6000",
                        p,
                        cx,
                    )))
                    .child(
                        p.icon_button("reset-scrollback", REFRESH)
                            .tooltip(p.tip(self.t("还原为 6000 行", "Reset to 6000")))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.edit_style(cx, |s| s.scrollback = 6000)
                            })),
                    ),
            )
    }
}

#[test]
fn scrollback_drag_stays_in_range() {
    assert_eq!(scrollback_at(-20.), 1000);
    assert_eq!(scrollback_at(TRACK * 0.5), 26000);
    assert_eq!(scrollback_at(TRACK + 20.), 50000);
}

#[test]
fn only_complete_six_digit_rgb_values_are_accepted() {
    assert_eq!(hex("#ABCDEF"), Some(0xabcdef));
    assert_eq!(hex("000000"), Some(0));
    for s in ["#abc", "+00000", "invalid", "abcdef12"] {
        assert_eq!(hex(s), None);
    }
}
