use super::*;
use gpui::{Anchor, AnchoredPositionMode, Bounds, anchored, deferred, point, size};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Value {
    Scope(Scope),
    Inactive,
    Shell(u64),
}

struct Choice {
    value: Value,
    label: String,
    hint: String,
}

impl Workspace {
    fn template_choices(&self, picker: Picker) -> Vec<Choice> {
        let current = self.project_id();
        let focused = self.template_session();
        match picker {
            Picker::Scope => {
                let project = match self.templates.scope {
                    Scope::Project(id) => id,
                    _ => current,
                };
                let session = focused
                    .zip(current)
                    .map(|(tab, project)| Value::Scope(Scope::Session { tab, project }))
                    .unwrap_or(Value::Inactive);
                vec![
                    Choice {
                        value: Value::Scope(Scope::Global),
                        label: self.t("全局", "Global").into(),
                        hint: self.t("所有项目可用", "Available across projects").into(),
                    },
                    Choice {
                        value: Value::Scope(Scope::Project(project)),
                        label: self.t("项目", "Project").into(),
                        hint: self.t("仅所选项目可用", "Only the selected project").into(),
                    },
                    Choice {
                        value: session,
                        label: self.t("会话", "Session").into(),
                        hint: if focused.is_some() {
                            self.t(
                                "仅当前会话可用，退出后清除",
                                "Only this session, cleared on exit",
                            )
                        } else {
                            self.t("请先打开一个会话", "Open a session first")
                        }
                        .into(),
                    },
                ]
            }
            Picker::Project => std::iter::once(Choice {
                value: Value::Scope(Scope::Project(None)),
                label: self.t("请选择项目", "Select a project").into(),
                hint: self
                    .t("保存时必须选择项目", "Choose a project before saving")
                    .into(),
            })
            .chain(
                self.project()
                    .into_iter()
                    .chain(self.prefs.projects.iter().filter(|p| Some(p.id) != current))
                    .map(|project| {
                        let marker = if Some(project.id) == current {
                            self.t("当前 · ", "Current · ")
                        } else {
                            ""
                        };
                        Choice {
                            value: Value::Scope(Scope::Project(Some(project.id))),
                            label: format!("{marker}{} #{}", project.name, project.id),
                            hint: format!("{} · {}", project.name, project.path.display()),
                        }
                    }),
            )
            .collect(),
            Picker::Shell => self
                .here()
                .filter(|t| self.compatible_shell(t))
                .map(|tab| {
                    let marker = if Some(tab.id) == focused {
                        self.t("当前 · ", "Focused · ")
                    } else {
                        ""
                    };
                    let label = format!("{marker}{} #{}", self.prefs.tool_label(tab.tool), tab.id);
                    Choice {
                        value: Value::Shell(tab.id),
                        hint: label.clone(),
                        label,
                    }
                })
                .collect(),
        }
    }

    fn selected_value(&self, picker: Picker) -> Option<Value> {
        match picker {
            Picker::Scope | Picker::Project => Some(Value::Scope(self.templates.scope)),
            Picker::Shell => self.template_shell().map(|tab| Value::Shell(tab.id)),
        }
    }

    fn picker_locked(&self, picker: Picker) -> bool {
        match picker {
            Picker::Scope => self.templates.id.is_some(),
            Picker::Project => {
                self.templates.id.is_some()
                    || self.prefs.projects.is_empty()
                    || !matches!(self.templates.scope, Scope::Project(_))
            }
            Picker::Shell => {
                self.templates.scope.tab().is_some()
                    || self.templates.value(Field::Command).trim().is_empty()
            }
        }
    }

    fn choose_template_value(&mut self, picker: Picker, value: Value) {
        if self.templates.picker != Some(picker)
            || self.picker_locked(picker)
            || !self
                .template_choices(picker)
                .iter()
                .any(|c| c.value == value)
        {
            return;
        }
        match value {
            Value::Scope(scope) => self.templates.change_scope(scope),
            Value::Shell(id) => {
                self.templates.shell = Some(id);
                self.templates.focus(None);
            }
            Value::Inactive => {}
        }
    }

    pub(super) fn open_template_picker(&mut self, picker: Picker) {
        if self.picker_locked(picker) {
            return;
        }
        self.preedit.clear();
        self.templates.focus(None);
        let options = self.template_choices(picker);
        if options.is_empty() {
            return;
        }
        let selected = self.selected_value(picker);
        let index = options
            .iter()
            .position(|c| Some(c.value) == selected)
            .unwrap_or_default();
        self.templates.picker = Some(picker);
        if picker != Picker::Shell {
            self.templates.form_scroll.scroll_to_item(3);
        }
        self.templates.highlighted = Some(options[index].value);
        self.templates.picker_scroll = UniformListScrollHandle::new();
        self.templates
            .picker_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
    }

    pub(super) fn template_picker_key(&mut self, picker: Picker, key: &str) {
        let choices = self.template_choices(picker);
        if choices.is_empty() || key == "tab" {
            self.templates.focus(None);
            return;
        }
        let selected = choices
            .iter()
            .position(|c| Some(c.value) == self.templates.highlighted);
        let next = match key {
            "enter" => {
                if let Some(index) = selected {
                    self.choose_template_value(picker, choices[index].value);
                }
                return;
            }
            "up" => selected.unwrap_or_default().saturating_sub(1),
            "down" => selected.map_or(0, |n| (n + 1).min(choices.len() - 1)),
            "home" => 0,
            "end" => choices
                .iter()
                .rposition(|c| c.value != Value::Inactive)
                .unwrap_or(0),
            _ => return,
        };
        if choices[next].value != Value::Inactive {
            self.templates.highlighted = Some(choices[next].value);
            self.templates
                .picker_scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
        }
    }

    pub(super) fn template_picker(&self, picker: Picker, p: Theme, cx: &Context<Self>) -> Div {
        let label = match picker {
            Picker::Scope => self.templates.scope.label(self.lang()).to_owned(),
            Picker::Project => self
                .templates
                .scope
                .project()
                .and_then(|id| self.prefs.project(id))
                .map(|project| format!("{} #{}", project.name, project.id))
                .unwrap_or_else(|| self.t("请选择项目", "Select a project").into()),
            Picker::Shell => self
                .template_shell()
                .map(|tab| format!("{} #{}", self.prefs.tool_label(tab.tool), tab.id))
                .unwrap_or_else(|| self.t("选择运行中的 Shell", "Select a shell").into()),
        };
        let open = self.templates.picker == Some(picker);
        let locked = self.picker_locked(picker);
        let trigger = row()
            .id(("template-selector", picker as usize))
            .w_full()
            .h(px(32.))
            .gap(px(6.))
            .px(px(9.))
            .rounded_md()
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(if open { p.accent } else { p.line }))
            .child(text(&label, 13., p.text).flex_1().min_w_0().truncate())
            .child(icon(DOWN, 14., p.muted))
            .tooltip(p.tip(label))
            .when(locked, |el| el.opacity(0.65))
            .when(!locked, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.border_color(rgb(p.muted)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, _: &gpui::MouseDownEvent, _, cx| {
                            if open {
                                ui.templates.focus(None)
                            } else {
                                ui.open_template_picker(picker)
                            }
                            cx.notify();
                        }),
                    )
            });
        let selector = col().relative().w_full().flex_none().child(trigger);
        if !open {
            return selector;
        }
        let choices = self.template_choices(picker);
        let count = choices.len();
        if count == 0 {
            return selector;
        }
        let current = self.selected_value(picker);
        let list = uniform_list(
            ("template-options", picker as usize),
            count,
            cx.processor(move |ui, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| {
                        let choice = &choices[index];
                        let value = choice.value;
                        let checked = current == Some(value);
                        row()
                            .id(("template-item", index))
                            .h(px(32.))
                            .px(px(9.))
                            .gap(px(6.))
                            .rounded_md()
                            .when(ui.templates.highlighted == Some(value), |el| {
                                el.bg(rgb(p.hover))
                            })
                            .child(
                                text(&choice.label, 13., if checked { p.accent } else { p.text })
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .when(checked, |el| el.child(icon(CHECK, 14., p.accent)))
                            .tooltip(p.tip(choice.hint.clone()))
                            .when(value == Value::Inactive, |el| el.opacity(0.5))
                            .when(value != Value::Inactive, |el| {
                                el.cursor_pointer()
                                    .hover(move |s| s.bg(rgb(p.active)))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.choose_template_value(picker, value);
                                        cx.notify();
                                    }))
                            })
                    })
                    .collect()
            }),
        )
        .h(px(32. * count.min(6) as f32))
        .flex_none()
        .track_scroll(&self.templates.picker_scroll);
        let width = if picker == Picker::Scope { 200. } else { 268. };
        let menu = col()
            .id("template-dropdown")
            .occlude()
            .w(px(width))
            .p(px(4.))
            .bg(rgb(p.panel))
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(rgb(p.line))
            .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                if ui.templates.picker == Some(picker) {
                    ui.templates.focus(None);
                    cx.notify();
                }
            }))
            .child(list);
        selector.child(
            div().absolute().left_0().top_0().child(
                deferred(
                    anchored()
                        .position_mode(AnchoredPositionMode::Local)
                        .attach(
                            Bounds::new(Default::default(), size(px(width), px(32.))),
                            Anchor::BottomLeft,
                        )
                        .offset(point(px(0.), px(4.)))
                        .child(menu),
                )
                .with_priority(3),
            ),
        )
    }
}
