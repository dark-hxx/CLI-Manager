use super::*;
use gpui::{Pixels, Size, anchored, deferred, point};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct QuickTarget {
    project: Option<u64>,
    session: Option<(u64, uuid::Uuid)>,
}

fn submission(command: &str, mode: TermMode) -> Option<Vec<u8>> {
    if mode.contains(TermMode::ALT_SCREEN) || !single_line(command) || command.trim().is_empty() {
        return None;
    }
    let mut bytes = keys::paste(command, mode);
    bytes.push(b'\r');
    Some(bytes)
}

impl Workspace {
    pub(crate) fn quick_target(&self) -> Option<QuickTarget> {
        self.menu.as_ref()?.quick
    }

    fn current_quick_target(&self) -> QuickTarget {
        let session = self.active().filter(|&id| self.visible(id)).and_then(|id| {
            let tab = self.tab(id)?;
            if tab.parked || !self.compatible_shell(tab) {
                return None;
            }
            Some((id, tab.session()?.id))
        });
        QuickTarget {
            project: self.project_id(),
            session,
        }
    }

    pub(crate) fn open_quick_templates(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Settings || self.confirm.is_some() || self.editor.is_some() {
            return;
        }
        let target = self.current_quick_target();
        self.popup(0, Default::default(), cx);
        if let Some(menu) = &mut self.menu {
            menu.quick = Some(target);
        }
        self.templates.focus(Some(Field::Search));
    }

    fn dismiss_quick(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.preedit.clear();
        self.templates.blur();
        cx.notify();
    }

    pub(crate) fn quick_template_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let ctrl = key.modifiers.control;
        let line = &mut self.templates.lines[Field::Search as usize];
        match key.key.as_str() {
            "escape" => self.dismiss_quick(cx),
            "a" if ctrl => line.select_all(),
            "c" if ctrl && line.selected() => {
                cx.write_to_clipboard(ClipboardItem::new_string(line.selected_text().to_owned()))
            }
            "v" if ctrl => {
                if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.template_insert(&value);
                }
            }
            name @ ("backspace" | "delete" | "left" | "right" | "home" | "end") => line.edit(name),
            "enter" | "tab" | "up" | "down" => return true,
            _ => return ctrl || key.modifiers.alt,
        }
        cx.notify();
        true
    }

    fn run_quick(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(target) = self.quick_target() else {
            return;
        };
        if target != self.current_quick_target() || !self.preedit.is_empty() {
            self.dismiss_quick(cx);
            self.show(self.t("目标已变化，未执行", "Target changed. Not run."), cx);
            return;
        }
        let Some((tab, identity)) = target.session else {
            return;
        };
        let Some((_, item)) = self
            .matching_templates()
            .into_iter()
            .find(|(id, _)| *id == key)
        else {
            return;
        };
        let command = match item.expand(self.project(), self.lang()) {
            Ok(command) => command,
            Err(reason) => {
                self.templates.error = Some(reason);
                cx.notify();
                return;
            }
        };
        let sent = self.session(tab).is_some_and(|session| {
            session.id == identity
                && !session.done()
                && submission(&command, session.mode()).is_some_and(|bytes| session.input(bytes))
        });
        self.dismiss_quick(cx);
        if !sent {
            self.show(
                self.t("终端不可用，未执行", "Terminal unavailable. Not run."),
                cx,
            );
        }
    }

    fn manage_quick(&mut self, key: Option<Key>, delete: bool, cx: &mut Context<Self>) {
        if self.quick_target().is_none() {
            return;
        }
        if delete && let Some(id) = key {
            if !matches!(self.templates.pending, Some(Pending::Delete(selected)) if selected == id)
            {
                self.templates.pending = Some(Pending::Delete(id));
                cx.notify();
                return;
            }
            self.templates.select(key, &self.prefs);
            self.templates.pending = Some(Pending::Delete(id));
            self.confirm_template(cx);
            self.dismiss_quick(cx);
            return;
        }
        self.navigate(Page::Settings, cx);
        self.section = Section::Templates;
        self.select_template(key, cx);
    }

    pub(crate) fn quick_templates(
        &self,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = self.side_theme();
        let target = self.quick_target();
        let ready = target
            .is_some_and(|value| value.session.is_some() && value == self.current_quick_target());
        let items: Vec<_> = self
            .matching_templates()
            .into_iter()
            .filter(|(_, item)| item.visible_to(self.project_id()))
            .collect();
        let left = if self.prefs.workspace_layout.panel_left {
            46.
        } else {
            f32::from(viewport.width) - 408.
        };
        let header = row()
            .flex_none()
            .gap(px(8.))
            .child(theme.symbol(symbols::TEMPLATE, 18.))
            .child(
                text(self.t("命令模板", "Command templates"), 15., theme.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(theme.badge(items.len().to_string()))
            .child(div().flex_1())
            .child(
                theme
                    .button("quick-new", "")
                    .h(px(27.))
                    .gap(px(4.))
                    .child(icon(ADD, 13., theme.accent))
                    .child(self.t("新建", "New"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.manage_quick(None, false, cx))),
            );
        let list = col().id("quick-list").min_h_0().overflow_y_scroll().gap(px(5.))
            .when(items.is_empty(), |list| list.child(text(self.t("没有匹配的命令模板", "No matching templates"), 13., theme.muted).p(px(16.))))
            .children(items.into_iter().enumerate().map(|(index, (key, item))| {
                let deleting = matches!(self.templates.pending, Some(Pending::Delete(selected)) if selected == key);
                let preview = item.expand(self.project(), self.lang());
                let enabled = ready && preview.is_ok();
                let command = preview.unwrap_or_else(str::to_owned);
                row().id(("quick-row", index)).flex_none().gap(px(6.)).p(px(8.)).rounded_lg()
                    .bg(rgb(theme.panel)).hover(move |style| style.bg(rgb(theme.hover)))
                    .child(icon(TERMINAL, 17., theme.accent))
                    .child(col().flex_1().min_w_0().gap(px(3.))
                        .child(row().gap(px(6.))
                            .child(text(&item.name, 13., theme.text).min_w_0().truncate().font_weight(FontWeight::SEMIBOLD))
                            .child(theme.badge(match key {
                                Key::Session { .. } => self.t("会话", "Session"),
                                _ if item.project.is_some() => self.t("项目", "Project"),
                                _ => self.t("全局", "Global"),
                            })))
                        .child(text(&command, 11.5, theme.muted).truncate().id(("quick-preview", index)).tooltip(theme.tip(command))))
                    .when(!deleting, |entry| entry.child(row()
                        .child(theme.icon_button(("quick-run", index), PLAY)
                            .when(!enabled, |button| button.opacity(0.35).cursor_default())
                            .when(enabled, |button| button.tooltip(theme.tip(self.t("执行并发送回车", "Run and send Enter")))
                                .on_click(cx.listener(move |ui, _, _, cx| ui.run_quick(key, cx)))))
                        .child(theme.icon_button(("quick-edit", index), PEN).tooltip(theme.tip(self.t("编辑", "Edit")))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.manage_quick(Some(key), false, cx))))
                        .child(theme.icon_button(("quick-delete", index), TRASH).tooltip(theme.tip(self.t("删除", "Delete")))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.manage_quick(Some(key), true, cx))))))
                    .when(deleting, |entry| entry
                        .child(theme.button(("quick-confirm", index), self.t("确认删除", "Delete?")).text_color(rgb(theme.red))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.manage_quick(Some(key), true, cx))))
                        .child(theme.icon_button(("quick-cancel", index), CROSS).on_click(cx.listener(|ui, _, _, cx| {
                            ui.templates.pending = None;
                            cx.notify();
                        }))))
            }));
        let panel = col()
            .id("quick-templates")
            .occlude()
            .w(px(360.))
            .max_h((viewport.height - px(88.)).min(px(520.)))
            .p(px(12.))
            .gap(px(10.))
            .rounded_xl()
            .shadow_lg()
            .border_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.bg))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| ui.dismiss_quick(cx)))
            .child(header)
            .child(self.template_input(
                Field::Search,
                self.t("搜索名称、命令或描述…", "Search templates…"),
                theme,
                cx,
            ))
            .child(self.template_filters(theme, cx))
            .when(!ready, |panel| {
                panel.child(text(
                    self.t(
                        "请在活动的本地 Shell 普通屏中执行",
                        "Run from a local shell on its normal screen",
                    ),
                    12.,
                    theme.muted,
                ))
            })
            .when_some(self.templates.error, |panel, error| {
                panel.child(text(error, 12., theme.red))
            })
            .child(list);
        deferred(
            anchored()
                .position(point(px(left), px(72.)))
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .with_priority(2)
    }
}

#[test]
fn quick_execution_terminates_only_valid_single_line_commands() {
    assert_eq!(
        submission("echo ok", TermMode::empty()).unwrap(),
        b"echo ok\r"
    );
    assert_eq!(
        submission("echo ok", TermMode::BRACKETED_PASTE).unwrap(),
        b"\x1b[200~echo ok\x1b[201~\r"
    );
    assert!(submission("echo ok", TermMode::ALT_SCREEN).is_none());
    for command in [" ", "echo first\rsecond", "echo\n", "\x1b"] {
        assert!(submission(command, TermMode::empty()).is_none());
    }
}
