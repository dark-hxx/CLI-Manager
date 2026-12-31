//! 远程项目的新建、编辑和克隆表单。选项与目录都来自对方电脑。
use super::{Code, Draft, Editor, Line, form::*, provider::code::Slot};
use crate::{
    remote::link::Link,
    settings::mix,
    style::*,
    tree::remote_edit::{folder_paths, refusal},
    workspace::Workspace,
};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, rgb, rgba};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    New,
    Edit,
    Clone,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct Choice {
    id: String,
    label: String,
    #[serde(default = "yes")]
    installed: bool,
}

fn yes() -> bool {
    true
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Options {
    writable: bool,
    reason: Option<String>,
    tools: Vec<Choice>,
    shells: Vec<Choice>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Listing {
    path: String,
    parent: Option<String>,
    entries: Vec<Entry>,
    roots: Vec<Entry>,
    truncated: bool,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    path: String,
    #[serde(default)]
    hidden: bool,
}

pub(super) struct RemoteForm {
    plugin_id: String,
    host_id: String,
    host_label: String,
    mode: Mode,
    /// 打开表单时对方给出的内容，提交时只带改过的字段。
    original: Value,
    options: Options,
    folders: Vec<Vec<String>>,
    group: Vec<String>,
    tool: Option<String>,
    shell: Option<String>,
    /// 保留的环境变量，对方只给名称。
    env: Vec<String>,
    browse: Option<Listing>,
}

impl RemoteForm {
    pub(super) fn has_tool(&self) -> bool {
        self.tool.is_some()
    }

    /// 收起目录列表；没有打开时返回假。
    pub(super) fn close_browse(&mut self) -> bool {
        self.browse.take().is_some()
    }
}

fn text_of(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn names_of(value: &Value) -> Vec<String> {
    Vec::deserialize(value).unwrap_or_default()
}

/// 环境变量的改动；没有改动时为空。解析失败不带出填写的内容。
fn env_patch(raw: &str, keep: &[String], original: &Value) -> Result<Option<Value>, ()> {
    let raw = raw.trim();
    let set: BTreeMap<String, String> = if raw.is_empty() {
        BTreeMap::new()
    } else {
        serde_json::from_str(raw).map_err(|_| ())?
    };
    if set.is_empty() && keep == names_of(original) {
        return Ok(None);
    }
    Ok(Some(json!({ "set": set, "keep": keep })))
}

impl Editor {
    fn remote_patch(&self, form: &RemoteForm) -> Result<Map<String, Value>, ()> {
        let line = |i: usize| self.fields[i].query.trim().to_owned();
        let mut patch = Map::new();
        for (key, value) in [
            ("name", json!(line(0))),
            ("path", json!(line(1))),
            ("group", json!(form.group)),
            ("color", json!(self.color)),
            ("tool", json!(form.tool)),
            ("shell", json!(form.shell)),
        ] {
            if value != form.original[key] {
                patch.insert(key.into(), value);
            }
        }
        // 与本机表单一致：参数只属于 CLI，启动命令只属于纯终端。
        let (key, value) = if form.has_tool() {
            ("args", line(2))
        } else {
            ("startupCmd", self.startup.raw().trim().to_owned())
        };
        if value != text_of(&form.original[key]) {
            patch.insert(key.into(), json!(value));
        }
        if let Some(env) = env_patch(self.environment.raw(), &form.env, &form.original["env"])? {
            patch.insert("env".into(), env);
        }
        Ok(patch)
    }
}

fn list(link: &Link, path: &str) -> Result<Listing, crate::plugins::remote_bridge::RpcError> {
    let params = if path.is_empty() {
        json!({})
    } else {
        json!({ "path": path })
    };
    let reply = link.call("project.browse", params, &[], TIMEOUT)?;
    Ok(Listing::deserialize(&reply.result).unwrap_or_default())
}

impl Workspace {
    pub(crate) fn new_remote_project(
        &mut self,
        plugin_id: String,
        host_id: String,
        group: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        self.open_remote_form(plugin_id, host_id, None, Mode::New, group, cx);
    }

    pub(crate) fn edit_remote_project(
        &mut self,
        plugin_id: String,
        host_id: String,
        project_id: String,
        duplicate: bool,
        cx: &mut Context<Self>,
    ) {
        let mode = if duplicate { Mode::Clone } else { Mode::Edit };
        self.open_remote_form(plugin_id, host_id, Some(project_id), mode, Vec::new(), cx);
    }

    /// 先问对方有哪些选项（编辑时连同当前内容），能改才打开表单。
    fn open_remote_form(
        &mut self,
        plugin_id: String,
        host_id: String,
        project_id: Option<String>,
        mode: Mode,
        group: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let (pid, hid) = (plugin_id.clone(), host_id.clone());
        self.remote_edit_task(
            &pid,
            &hid,
            move |link| {
                let options = link.call("project.options", json!({}), &[], TIMEOUT)?;
                let mut result = options.result;
                if let Some(id) = project_id
                    && result["options"]["writable"] == true
                {
                    let params = json!({ "remoteProjectId": id });
                    result = link.call("project.get", params, &[], TIMEOUT)?.result;
                }
                Ok(result)
            },
            move |ui, result, cx| {
                let mut result = match result {
                    Ok(result) => result,
                    Err(err) => return ui.show(err, cx),
                };
                let options = Options::deserialize(&result["options"]).unwrap_or_default();
                if !options.writable {
                    return ui.show(refusal(options.reason.as_deref(), ui.lang()), cx);
                }
                let Some(host) = ui.remote.find_host(&plugin_id, &host_id) else {
                    return;
                };
                let host_label = host.label.clone();
                let folders = folder_paths(
                    ui.remote.projects_for(&plugin_id, &host_id),
                    ui.remote.folders_for(&plugin_id, &host_id),
                );
                let original = result["project"].take();
                let string = |key: &str| original[key].as_str().map(str::to_owned);
                let mut name = text_of(&original["name"]);
                if mode == Mode::Clone {
                    name = format!("{name} {}", ui.t("副本", "copy"));
                }
                let form = RemoteForm {
                    plugin_id,
                    host_id,
                    host_label,
                    mode,
                    options,
                    folders,
                    group: if mode == Mode::New {
                        group
                    } else {
                        names_of(&original["group"])
                    },
                    tool: string("tool"),
                    shell: string("shell"),
                    env: names_of(&original["env"]),
                    browse: None,
                    original,
                };
                let original = &form.original;
                let color = original["color"].as_u64().and_then(|c| c.try_into().ok());
                let path = Line::from_text(text_of(&original["path"]));
                let args = Line::from_text(text_of(&original["args"]));
                let startup = Code::plain(&text_of(&original["startupCmd"]));
                let mut editor = Editor::new(Draft::Remote(Box::new(form)), name, None, color);
                editor.fields[1] = path;
                editor.fields[2] = args;
                editor.startup = startup;
                ui.show_editor(editor, cx);
            },
            cx,
        );
    }

    pub(super) fn submit_remote(&mut self, mut editor: Editor, cx: &mut Context<Self>) {
        let Draft::Remote(form) = &editor.draft else {
            return;
        };
        let patch = editor.remote_patch(form);
        let invalid = if editor.fields[1].query.trim().is_empty() {
            Some((
                1,
                self.t(
                    "请选择对方电脑上的工作目录",
                    "Choose a folder on the remote computer",
                ),
            ))
        } else if patch.is_err() {
            Some((
                3,
                self.t(
                    "环境变量需为 JSON 字符串键值对象",
                    "Use a JSON object with string values",
                ),
            ))
        } else {
            None
        };
        if let Some((index, msg)) = invalid {
            editor.error = Some(msg.into());
            editor.focus(index);
            self.editor = Some(editor);
            cx.notify();
            return;
        }
        let patch = patch.unwrap_or_default();
        let (plugin_id, host_id) = (form.plugin_id.clone(), form.host_id.clone());
        let id = &form.original["id"];
        let (method, params) = match form.mode {
            Mode::New => ("project.create", json!({ "project": patch })),
            Mode::Clone => ("project.create", json!({ "project": patch, "cloneOf": id })),
            Mode::Edit => (
                "project.update",
                json!({
                    "remoteProjectId": id,
                    "revision": form.original["revision"],
                    "patch": patch,
                }),
            ),
        };
        let token = Arc::new(());
        editor.pending = Some(token.clone());
        editor.error = None;
        self.editor = Some(editor);
        self.remote_edit_task(
            &plugin_id,
            &host_id,
            move |link| link.call(method, params, &[], TIMEOUT).map(|_| ()),
            move |ui, result, cx| {
                let Some(editor) = ui.editor.as_mut().filter(|e| e.waiting_for(&token)) else {
                    // 表单已关闭，失败仍要让用户知道。
                    if let Err(err) = result {
                        ui.show(err, cx);
                    }
                    return;
                };
                editor.pending = None;
                match result {
                    Ok(()) => {
                        ui.reset_input();
                        ui.show(ui.t("已保存到对方电脑", "Saved on the remote computer"), cx);
                    }
                    Err(err) => editor.error = Some(err),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// 列出对方的一个目录；空路径从对方的用户目录开始。
    fn browse_remote(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut().filter(|e| e.pending.is_none()) else {
            return;
        };
        let Draft::Remote(form) = &editor.draft else {
            return;
        };
        let (plugin_id, host_id) = (form.plugin_id.clone(), form.host_id.clone());
        let token = Arc::new(());
        editor.pending = Some(token.clone());
        self.remote_edit_task(
            &plugin_id,
            &host_id,
            move |link| list(link, &path),
            move |ui, result, _| {
                let Some(editor) = ui.editor.as_mut().filter(|e| e.waiting_for(&token)) else {
                    return;
                };
                editor.pending = None;
                let Draft::Remote(form) = &mut editor.draft else {
                    return;
                };
                match result {
                    Ok(listing) => {
                        form.browse = Some(listing);
                        editor.error = None;
                    }
                    Err(err) => editor.error = Some(err),
                }
            },
            cx,
        );
        cx.notify();
    }

    /// 点击后修改表单；等待对方回应时不接受修改。
    fn on_remote_form(
        &self,
        cx: &Context<Self>,
        change: impl Fn(&mut Editor, &mut RemoteForm) + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
        cx.listener(move |ui, _, _, cx| {
            if let Some(editor) = ui.editor.as_mut().filter(|e| e.pending.is_none()) {
                // 换出表单，修改时才能同时用到编辑器的其他部分。
                let draft = std::mem::replace(&mut editor.draft, Draft::New);
                editor.draft = match draft {
                    Draft::Remote(mut form) => {
                        change(editor, &mut form);
                        Draft::Remote(form)
                    }
                    other => other,
                };
                editor.error = None;
            }
            cx.notify();
        })
    }

    fn remote_browser(&self, listing: &Listing, p: Theme, cx: &Context<Self>) -> Div {
        let go = |path: String| {
            cx.listener(move |ui: &mut Self, _: &gpui::ClickEvent, _, cx| {
                ui.browse_remote(path.clone(), cx)
            })
        };
        let line = |id: gpui::ElementId, label: String, path: String| {
            row()
                .id(id)
                .flex_none()
                .gap(px(7.))
                .h(px(26.))
                .px(px(8.))
                .rounded_md()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(icon(FOLDER, 13., p.sub))
                .child(text(label, 12., p.text).min_w_0().truncate())
                .on_click(go(path))
        };
        let here = listing.path.clone();
        col()
            .border_1()
            .border_color(rgb(p.line))
            .rounded_lg()
            .bg(rgb(p.bg))
            .p(px(6.))
            .gap(px(5.))
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        text(listing.path.clone(), 12., p.sub)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        p.button("remote-browse-use", self.t("使用此目录", "Use this folder"))
                            .on_click(self.on_remote_form(cx, move |editor, form| {
                                editor.fields[1] = Line::from_text(here.clone());
                                form.browse = None;
                            })),
                    ),
            )
            .when(!listing.roots.is_empty(), |el| {
                el.child(row().flex_wrap().gap(px(4.)).children(
                    listing.roots.iter().enumerate().map(|(i, root)| {
                        line(
                            ("remote-root", i).into(),
                            root.name.clone(),
                            root.path.clone(),
                        )
                    }),
                ))
            })
            .child(
                col()
                    .id("remote-browse-list")
                    .max_h(px(190.))
                    .overflow_y_scroll()
                    .children(
                        listing
                            .parent
                            .clone()
                            .map(|up| line("remote-browse-up".into(), "..".into(), up)),
                    )
                    .children(
                        listing
                            .entries
                            .iter()
                            .filter(|e| !e.hidden)
                            .enumerate()
                            .map(|(i, e)| {
                                line(("remote-dir", i).into(), e.name.clone(), e.path.clone())
                            }),
                    ),
            )
            .when(listing.truncated, |el| {
                el.child(text(
                    self.t(
                        "目录过多，只列出一部分；可直接填写完整路径",
                        "Too many folders to list; you can type the full path",
                    ),
                    11.5,
                    p.muted,
                ))
            })
    }

    pub(super) fn remote_form_view(
        &self,
        e: &Editor,
        form: &RemoteForm,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let title = match form.mode {
            Mode::New => self.t("新建远程项目", "New remote project"),
            Mode::Edit => self.t("编辑远程项目", "Edit remote project"),
            Mode::Clone => self.t("克隆远程项目", "Clone remote project"),
        };
        let section = |label: &'static str| {
            col()
                .flex_none()
                .gap(px(5.))
                .child(text(label, 13., p.text).font_weight(FontWeight::MEDIUM))
        };
        let note = |label: &'static str| text(label, 11.5, p.muted);
        let focused = |index| e.index == index && e.pending.is_none();
        let chip = |id: gpui::ElementId, label: String, on: bool| {
            row()
                .id(id)
                .flex_none()
                .h(px(28.))
                .px(px(10.))
                .rounded_md()
                .cursor_pointer()
                .border_1()
                .border_color(rgb(if on { p.accent } else { p.line }))
                .when(on, |el| el.bg(rgb(mix(p.panel, p.accent, 8))))
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(text(label, 12., if on { p.accent } else { p.text }))
        };
        let chips = || row().flex_wrap().gap(px(5.));
        let groups = std::iter::once(&Vec::new())
            .chain(&form.folders)
            .cloned()
            .collect::<Vec<_>>();
        let path = e.fields[1].query.trim().to_owned();
        let body = col()
            .id("edit-content")
            .track_scroll(&e.form_scroll)
            .min_h_0()
            .overflow_y_scroll()
            .px(px(FORM_INSET))
            .py(px(16.))
            .gap(px(16.))
            .child(section(self.t("名称", "Name")).child(row().child(
                self.editor_line_field(
                    e,
                    0,
                    self.t("默认使用工作目录名", "Defaults to the folder name"),
                    p,
                    cx,
                ),
            )))
            .child(
                section(self.t("对方电脑上的路径", "Path on the remote computer"))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(self.editor_line_field(
                                e,
                                1,
                                self.t("输入绝对路径", "Absolute path"),
                                p,
                                cx,
                            ))
                            .child(
                                p.icon_button("remote-browse", FOLDER)
                                    .size(px(34.))
                                    .bg(rgb(p.rail))
                                    .tooltip(p.tip(self.t("浏览…", "Browse…")))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.browse_remote(path.clone(), cx)
                                    })),
                            ),
                    )
                    .children(form.browse.as_ref().map(|l| self.remote_browser(l, p, cx))),
            )
            .child(
                section(self.t("目录", "Folder")).child(
                    chips()
                        .id("remote-groups")
                        .max_h(px(130.))
                        .overflow_y_scroll()
                        .children(groups.into_iter().enumerate().map(|(i, group)| {
                            let label = if group.is_empty() {
                                self.t("顶层", "Top level").to_owned()
                            } else {
                                group.join(" / ")
                            };
                            chip(("remote-group", i).into(), label, group == form.group).on_click(
                                self.on_remote_form(cx, move |_, form| form.group = group.clone()),
                            )
                        })),
                ),
            )
            .child(
                section(self.t("CLI 工具", "CLI tool")).child(
                    chips()
                        .child(
                            chip(
                                "remote-tool-none".into(),
                                self.t("不使用", "None").into(),
                                form.tool.is_none(),
                            )
                            .on_click(self.on_remote_form(cx, |_, form| form.tool = None)),
                        )
                        .children(form.options.tools.iter().enumerate().map(|(i, tool)| {
                            let label = if tool.installed {
                                tool.label.clone()
                            } else {
                                format!("{} {}", tool.label, self.t("(未安装)", "(not installed)"))
                            };
                            let id = tool.id.clone();
                            let on = form.tool.as_ref() == Some(&id);
                            chip(("remote-tool", i).into(), label, on).on_click(
                                self.on_remote_form(cx, move |_, form| {
                                    form.tool = Some(id.clone())
                                }),
                            )
                        })),
                ),
            )
            .when(form.has_tool(), |el| {
                el.child(
                    section(self.t("CLI 启动参数", "CLI arguments")).child(row().child(
                        self.editor_line_field(
                            e,
                            2,
                            self.t(
                                "可选 · 空格分隔，带空格的参数用引号",
                                "Optional · quote arguments containing spaces",
                            ),
                            p,
                            cx,
                        ),
                    )),
                )
            })
            .child(
                section("Shell").child(
                    chips()
                        .child(
                            chip(
                                "remote-shell-none".into(),
                                self.t("默认", "Default").into(),
                                form.shell.is_none(),
                            )
                            .on_click(self.on_remote_form(cx, |_, form| form.shell = None)),
                        )
                        .children(form.options.shells.iter().enumerate().map(|(i, shell)| {
                            let id = shell.id.clone();
                            let on = form.shell.as_ref() == Some(&id);
                            chip(("remote-shell", i).into(), shell.label.clone(), on).on_click(
                                self.on_remote_form(cx, move |_, form| {
                                    form.shell = Some(id.clone())
                                }),
                            )
                        })),
                ),
            )
            .when(!form.has_tool(), |el| {
                el.child(
                    section(self.t("启动命令", "Startup command"))
                        .child(self.code_box(Slot::Startup, &e.startup, focused(4), 78., p, cx))
                        .child(note(self.t(
                            "启动此项目时执行。留空只打开 Shell。",
                            "Runs at project launch. Leave empty for a plain shell.",
                        ))),
                )
            })
            .child(
                section(self.t("环境变量（JSON）", "Environment (JSON)"))
                    .when(!form.env.is_empty(), |el| {
                        el.child(chips().children(form.env.iter().enumerate().map(|(i, name)| {
                            chip(("remote-env", i).into(), name.clone(), false)
                                .gap(px(5.))
                                .child(icon(CROSS, 10., p.muted))
                                .tooltip(p.tip(self.t("移除这个变量", "Remove this variable")))
                                .on_click(self.on_remote_form(cx, move |_, form| {
                                    if i < form.env.len() {
                                        form.env.remove(i);
                                    }
                                }))
                        })))
                    })
                    .child(self.code_box(
                        Slot::Environment,
                        &e.environment,
                        focused(3),
                        78.,
                        p,
                        cx,
                    ))
                    .child(note(self.t(
                        "只填要新增或改值的变量。已有变量不显示值；以明文保存在对方电脑，请勿填写密钥。",
                        "Only add or replace variables here. Existing values are not shown. Stored in plain text on the remote computer; do not enter secrets.",
                    ))),
            )
            .child(section(self.t("外观标记", "Color tag")).child(self.editor_colors(e, p, cx)));
        let submit = if e.pending.is_some() {
            self.t("请稍候…", "Working…")
        } else if form.mode == Mode::Edit {
            self.t("保存", "Save")
        } else {
            self.t("创建", "Create")
        };
        let header = row()
            .flex_none()
            .gap(px(9.))
            .px(px(FORM_INSET))
            .py(px(14.))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(text(title, 16., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(text(form.host_label.clone(), 12., p.muted).truncate()),
            )
            .child(
                p.icon_button("close-edit", CROSS)
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.reset_input();
                        cx.notify();
                    })),
            );
        let footer = col()
            .flex_none()
            .gap(px(10.))
            .px(px(FORM_INSET))
            .py(px(13.))
            .border_t_1()
            .border_color(rgb(p.line))
            .when_some(e.error.clone(), |el, err| {
                el.child(text(err, 12., p.red).line_height(gpui::rems(1.15)))
            })
            .child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        p.button("cancel-edit", self.t("取消", "Cancel"))
                            .h(px(34.))
                            .min_w(px(80.))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.reset_input();
                                cx.notify();
                            })),
                    )
                    .child(
                        p.primary("save-edit")
                            .h(px(34.))
                            .min_w(px(80.))
                            .child(submit)
                            .on_click(cx.listener(|ui, _, _, cx| ui.submit_editor(cx))),
                    ),
            );
        let shade = if p.light_surface() {
            0x0b13206b
        } else {
            0x00000099
        };
        col()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(shade))
            .items_center()
            .justify_center()
            .py(px(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .relative()
                    .w(px(DIALOG_WIDTH))
                    .max_h(gpui::relative(0.86))
                    .min_h_0()
                    .rounded_xl()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .shadow_lg()
                    .child(header)
                    .child(body)
                    .child(footer),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(original: Value) -> Editor {
        let form = RemoteForm {
            plugin_id: "p".into(),
            host_id: "h".into(),
            host_label: "demo".into(),
            mode: Mode::Edit,
            options: Options::default(),
            folders: Vec::new(),
            group: names_of(&original["group"]),
            tool: original["tool"].as_str().map(str::to_owned),
            shell: None,
            env: names_of(&original["env"]),
            browse: None,
            original,
        };
        let name = text_of(&form.original["name"]);
        let path = text_of(&form.original["path"]);
        let mut editor = Editor::new(Draft::Remote(Box::new(form)), name, None, None);
        editor.fields[1] = Line::from_text(path);
        editor
    }

    fn patch(editor: &Editor) -> Value {
        let Draft::Remote(form) = &editor.draft else {
            unreachable!()
        };
        json!(editor.remote_patch(form).unwrap())
    }

    #[test]
    fn only_changed_fields_are_submitted() {
        let mut e = editor(json!({
            "name": "demo", "path": "/srv/demo", "group": ["A"], "color": null,
            "tool": "claude", "shell": null, "args": "", "startupCmd": "", "env": ["LANG"],
        }));
        assert_eq!(patch(&e), json!({}));
        e.fields[0] = Line::from_text("other".into());
        if let Draft::Remote(form) = &mut e.draft {
            form.tool = None;
        }
        assert_eq!(patch(&e), json!({ "name": "other", "tool": null }));
    }

    #[test]
    fn kept_variables_are_named_and_never_read_back() {
        let names = json!(["A", "B"]);
        let keep = vec!["A".to_owned()];
        assert_eq!(env_patch("{}", &names_of(&names), &names), Ok(None));
        assert_eq!(
            env_patch(r#"{"C":"1"}"#, &keep, &names),
            Ok(Some(json!({ "set": { "C": "1" }, "keep": ["A"] })))
        );
        assert_eq!(env_patch("{oops", &keep, &names), Err(()));
    }
}
