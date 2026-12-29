use crate::{
    style::{CROSS, SEARCH, Theme, icon, row, text},
    workspace::Workspace,
};
use gpui::{Context, Div, FontWeight, Keystroke, prelude::*, px, rgb};

mod line;
pub use line::Line;
pub(crate) use line::{Caret, Input, hide};

#[derive(Default)]
pub struct Find {
    line: Line,
    matched: Option<bool>,
}
impl Find {
    pub fn insert(&mut self, input: &str) {
        self.line.insert(input, 256);
        self.matched = None;
    }
}

impl Workspace {
    pub fn open_find(&mut self, cx: &mut Context<Self>) {
        if self.active().and_then(|id| self.session(id)).is_none() {
            self.show(self.t("当前没有可搜索的终端", "No terminal to search"), cx);
            return;
        }
        self.reset_input();
        self.find = Some(Find::default());
        cx.notify();
    }

    fn submit_find(&mut self, newer: bool, cx: &mut Context<Self>) {
        let Some(session) = self.active().and_then(|id| self.session(id)) else {
            return;
        };
        let Some(find) = &self.find else { return };
        if find.line.query.is_empty() || !self.preedit.is_empty() {
            return;
        }
        let found = session.find(&find.line.query, newer, find.matched == Some(true));
        if let Some(find) = &mut self.find {
            find.matched = Some(found);
            find.line.collapse_selection();
        }
        cx.notify();
    }

    pub fn find_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        match key.key.as_str() {
            "escape" => self.reset_input(),
            "enter" => self.submit_find(key.modifiers.shift, cx),
            "a" | "f" if key.modifiers.control => find.line.select_all(),
            "v" if key.modifiers.control => self.paste(cx),
            "c" if key.modifiers.control && find.line.selected() => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                    find.line.selected_text().to_owned(),
                ));
            }
            "c" if key.modifiers.control => self.copy(cx),
            name => {
                find.line.edit(name);
                if matches!(name, "delete" | "backspace") {
                    find.matched = None;
                }
            }
        }
        cx.notify();
    }

    pub fn find_bar(&self, find: &Find, p: Theme, cx: &Context<Self>) -> Div {
        let field = self.line_field(
            &find.line,
            self.t("查找终端内容 · Enter", "Find in terminal · Enter"),
            p,
            cx,
        );
        row()
            .h(px(crate::terminal_tabs::BAR_HEIGHT))
            .flex_none()
            .px(px(12.))
            .gap(px(8.))
            .bg(rgb(p.rail))
            .child(p.home(SEARCH, 16., p.accent))
            .child(field)
            .when(find.matched == Some(false), |el| {
                el.child(
                    text(self.t("未找到", "No match"), 12., p.red).font_weight(FontWeight::MEDIUM),
                )
            })
            .child(
                p.button("older", "")
                    .child(icon("ArrowUp", 14., p.sub))
                    .child(self.t("较早", "Older"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.submit_find(false, cx))),
            )
            .child(
                p.button("newer", "")
                    .child(icon("ArrowDown", 14., p.sub))
                    .child(self.t("较新", "Newer"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.submit_find(true, cx))),
            )
            .child(
                p.icon_button("close-find", CROSS)
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.reset_input();
                        cx.notify();
                    })),
            )
    }
}
