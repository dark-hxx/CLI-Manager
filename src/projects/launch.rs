use super::*;
use crate::{model::Tool, plugins::Shortcut};
use gpui::ScrollHandle;

#[derive(Clone, PartialEq)]
enum Target {
    Local(Tool),
    Plugin(Shortcut),
}

// Keep the displayed ordering stable even when a plugin stops during selection.
pub(super) struct Launcher {
    options: Vec<Target>,
    cursor: usize,
    pub(super) scroll: ScrollHandle,
}

impl Launcher {
    pub(super) fn has_plugins(&self) -> bool {
        matches!(self.options.last(), Some(Target::Plugin(_)))
    }
}

impl Workspace {
    pub fn launch_menu(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(id) = self.project_id() else {
            self.new_project(None, cx);
            return;
        };
        self.open_launcher(id, position, false, cx);
    }

    pub(super) fn open_launcher(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        plugins_only: bool,
        cx: &mut Context<Self>,
    ) {
        let mut options = Vec::new();
        if !plugins_only {
            options.extend(
                self.prefs
                    .enabled_shells()
                    .chain(Tool::CLIS)
                    .map(Target::Local),
            );
        }
        options.extend(self.plugin_terminals(id).into_iter().map(Target::Plugin));
        if options.is_empty() {
            self.show(
                self.t("插件终端已不可用", "Plugin terminal unavailable"),
                cx,
            );
            return;
        }
        let default = Target::Local(self.default_tool());
        let cursor = options.iter().position(|t| t == &default).unwrap_or(0);
        let scroll = ScrollHandle::new();
        scroll.scroll_to_item(cursor);
        self.popup(id, position, cx);
        if let Some(menu) = &mut self.menu {
            menu.launch = Some(Launcher {
                options,
                cursor,
                scroll,
            });
        }
    }

    pub(super) fn launcher_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if key == "escape" {
            self.menu = None;
            cx.notify();
            return;
        }
        let Some(menu) = &mut self.menu else { return };
        let Some(launcher) = &mut menu.launch else {
            return;
        };
        let n = launcher.options.len();
        match key {
            "enter" => {
                let id = menu.target;
                let target = launcher.options[launcher.cursor].clone();
                self.pick_launch(id, target, cx);
                return;
            }
            "up" => launcher.cursor = (launcher.cursor + n - 1) % n,
            "down" => launcher.cursor = (launcher.cursor + 1) % n,
            "home" => launcher.cursor = 0,
            "end" => launcher.cursor = n - 1,
            _ => return,
        }
        launcher.scroll.scroll_to_item(launcher.cursor);
        cx.notify();
    }

    fn pick_launch(&mut self, id: u64, target: Target, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else { return };
        cx.notify();
        if id != menu.target
            || self.project_id() != Some(id)
            || !menu.launch.is_some_and(|l| l.options.contains(&target))
        {
            return;
        }
        match target {
            Target::Local(tool) => self.launch(tool, false, cx),
            Target::Plugin(cmd) if self.plugin_terminals(id).contains(&cmd) => {
                self.invoke_plugin(cmd, cx)
            }
            Target::Plugin(_) => self.show(
                self.t("插件终端已不可用", "Plugin terminal unavailable"),
                cx,
            ),
        }
    }

    pub(super) fn session_options(
        &self,
        id: u64,
        launcher: &Launcher,
        p: Theme,
        cx: &Context<Self>,
    ) -> Vec<gpui::Div> {
        let mut group = "";
        launcher
            .options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let (section, label, glyph) = match option {
                    Target::Local(tool) => (
                        if tool.is_shell() { "Shell" } else { "CLI" },
                        self.prefs.tool_label(*tool).to_owned(),
                        crate::editor::tool_icon(*tool, p).into_any_element(),
                    ),
                    Target::Plugin(cmd) => (
                        self.t("插件终端", "Plugin terminals"),
                        format!("{} · {}", cmd.name, cmd.title),
                        p.home(cmd.glyph, 15., p.sub).into_any_element(),
                    ),
                };
                let header = group != section;
                group = section;
                let target = option.clone();
                col()
                    .flex_none()
                    .when(header, |el| {
                        el.child(text(section, 11., p.muted).py(px(5.)).px(px(8.)))
                    })
                    .child(
                        row()
                            .id(("session-tool", index))
                            .h(px(30.))
                            .px(px(8.))
                            .gap(px(8.))
                            .cursor_pointer()
                            .rounded(px(6.))
                            .when(index == launcher.cursor, |r| r.bg(rgb(p.active)))
                            .when(index != launcher.cursor, |r| {
                                r.hover(move |r| r.bg(rgb(p.hover)))
                            })
                            .child(glyph)
                            .child(text(&label, 12., p.text).flex_1().truncate())
                            .when(matches!(option, Target::Plugin(_)), |r| {
                                r.tooltip(p.tip(label))
                            })
                            .when(*option == Target::Local(self.default_tool()), |r| {
                                r.child(icon(CHECK, 13., p.accent))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.pick_launch(id, target.clone(), cx);
                            })),
                    )
            })
            .collect()
    }
}
