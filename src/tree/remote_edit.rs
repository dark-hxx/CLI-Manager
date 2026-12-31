//! 远程项目与目录的管理：菜单项、行内改名和提交。
//! 改动都交给对方执行，树以对方随后推送的内容为准，这里不自行推算。
use super::{
    remote_menu::{menu_row, separator},
    *,
};
use crate::{
    artwork::NODE_ICONS,
    model::Language,
    plugins::remote_bridge::{ErrorCode, RpcError},
    remote::{
        RemoteFolder, RemoteHost, RemoteProject,
        link::{Link, explain},
    },
    workspace::Confirm,
};
use gpui::{ElementId, Stateful};
use serde_json::{Value, json};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(30);

/// 远程树里正在行内编辑的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteEdit {
    pub plugin_id: String,
    pub host_id: String,
    pub node: RemoteNode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteNode {
    Host,
    Project(String),
    Folder(Vec<String>),
    /// 在这个目录下新建，空为顶层。
    NewFolder(Vec<String>),
}

impl RemoteEdit {
    pub(super) fn on(&self, plugin_id: &str, host_id: &str) -> bool {
        self.plugin_id == plugin_id && self.host_id == host_id
    }
}

/// 菜单里展开的一组选项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuOpen {
    Look,
    Move,
}

/// 菜单正在改的对象，图标、颜色和位置对项目与目录是同一套操作。
#[derive(Clone)]
enum Target {
    Project(String),
    Folder(Vec<String>),
}

fn split_key(path_key: &str) -> Vec<String> {
    path_key
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// 主机下的全部目录，父目录在前：对方声明的，加上项目所在的各级目录。
pub(crate) fn folder_paths(
    projects: &[RemoteProject],
    folders: &[RemoteFolder],
) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let known = folders.iter().map(|f| &f.path);
    for path in known.chain(projects.iter().map(|p| &p.group)) {
        for depth in 1..=path.len() {
            if !out.iter().any(|p| p == &path[..depth]) {
                out.push(path[..depth].to_vec());
            }
        }
    }
    out
}

/// 可以移入的位置，空路径是顶层。目录不能移进自己或下级目录，也不列出当前位置。
fn destinations(target: &Target, current: &[String], all: Vec<Vec<String>>) -> Vec<Vec<String>> {
    std::iter::once(Vec::new())
        .chain(all)
        .filter(|path| path != current)
        .filter(|path| match target {
            Target::Folder(own) => !path.starts_with(own),
            Target::Project(_) => true,
        })
        .collect()
}

pub(crate) fn explain_edit(err: &RpcError, lang: Language) -> String {
    if err.is(ErrorCode::Unsupported) {
        return refusal(Some("host_outdated"), lang).to_owned();
    }
    explain(err, lang)
}

/// 对方现在不能改项目的原因。
pub(crate) fn refusal(reason: Option<&str>, lang: Language) -> &'static str {
    match reason {
        Some("not_authorized") => lang.t(
            "对方尚未允许远程编辑项目。请在那台电脑的「插件 → 局域网远程」里打开「允许远程编辑项目」",
            "Remote project editing is off. Turn on “Allow remote project editing” under Plugins → LAN Remote on that computer",
        ),
        _ => lang.t(
            "对方的 FarDock 版本较旧，还不能远程编辑项目，请先更新那台电脑",
            "Update FarDock on the remote computer to edit its projects",
        ),
    }
}

/// 先取最新修订号再提交，避免覆盖对方刚做的改动。
fn patch_project(link: &Link, id: &str, patch: Value) -> Result<(), RpcError> {
    let got = link.call(
        "project.get",
        json!({ "remoteProjectId": id }),
        &[],
        TIMEOUT,
    )?;
    let revision = &got.result["project"]["revision"];
    link.call(
        "project.update",
        json!({ "remoteProjectId": id, "revision": revision, "patch": patch }),
        &[],
        TIMEOUT,
    )
    .map(|_| ())
}

impl Workspace {
    /// 在后台调用对方，结果回到界面线程；错误已转成可显示的说明。
    pub(crate) fn remote_edit_task<T: Send + 'static>(
        &mut self,
        plugin_id: &str,
        host_id: &str,
        work: impl FnOnce(&Link) -> Result<T, RpcError> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let lang = self.lang();
        let (plugin_id, host_id) = (plugin_id.to_owned(), host_id.to_owned());
        let task = cx.background_spawn(async move {
            Link::find(&plugin_id, &host_id)
                .ok_or_else(|| RpcError::new(ErrorCode::HostOffline, "offline"))
                .and_then(|link| work(&link))
                .map_err(|e| explain_edit(&e, lang))
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |ui, cx| {
                done(ui, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn remote_edit_run(
        &mut self,
        plugin_id: &str,
        host_id: &str,
        work: impl FnOnce(&Link) -> Result<(), RpcError> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        self.remote_edit_task(
            plugin_id,
            host_id,
            work,
            |ui, result, cx| {
                if let Err(err) = result {
                    ui.show(err, cx);
                }
            },
            cx,
        );
    }

    pub(crate) fn remote_edit_call(
        &mut self,
        plugin_id: &str,
        host_id: &str,
        method: &'static str,
        params: Value,
        cx: &mut Context<Self>,
    ) {
        self.remote_edit_run(
            plugin_id,
            host_id,
            move |link| link.call(method, params, &[], TIMEOUT).map(|_| ()),
            cx,
        );
    }

    fn remote_patch(
        &mut self,
        plugin_id: &str,
        host_id: &str,
        target: Target,
        patch: Value,
        cx: &mut Context<Self>,
    ) {
        match target {
            Target::Project(id) => self.remote_edit_run(
                plugin_id,
                host_id,
                move |link| patch_project(link, &id, patch),
                cx,
            ),
            Target::Folder(path) => self.remote_edit_call(
                plugin_id,
                host_id,
                "project.folder.update",
                json!({ "path": path, "patch": patch }),
                cx,
            ),
        }
    }

    /// 打开行内输入框；所在的主机和上级目录会展开。
    fn begin_remote_edit(&mut self, edit: RemoteEdit, name: String, cx: &mut Context<Self>) {
        self.reset_input();
        let (pid, hid) = (&edit.plugin_id, &edit.host_id);
        self.remote.section_collapsed = false;
        if self.remote.is_host_collapsed(pid, hid) {
            self.remote.toggle_host(pid, hid);
        }
        if let RemoteNode::NewFolder(path) = &edit.node {
            for depth in 1..=path.len() {
                let key = path[..depth].join("/");
                if self.remote.is_folder_collapsed(pid, hid, &key) {
                    self.remote.toggle_folder(pid, hid, &key);
                }
            }
        }
        self.tree_edit = Some(TreeEdit {
            line: Line::from_text(name),
            tab: None,
            rename: None,
            parent: None,
            remote: Some(edit),
        });
        cx.notify();
    }

    pub(super) fn save_remote_edit(
        &mut self,
        edit: RemoteEdit,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let RemoteEdit {
            plugin_id,
            host_id,
            node,
        } = edit;
        // 只有主机可以留空（恢复电脑名），其余留空等于取消。
        if name.is_empty() && node != RemoteNode::Host {
            return;
        }
        match node {
            RemoteNode::Host => self.remote_rename_host(plugin_id, host_id, name, cx),
            RemoteNode::Project(id) => self.remote_patch(
                &plugin_id,
                &host_id,
                Target::Project(id),
                json!({ "name": name }),
                cx,
            ),
            RemoteNode::Folder(path) => {
                if path.last() != Some(&name) {
                    self.remote_patch(
                        &plugin_id,
                        &host_id,
                        Target::Folder(path),
                        json!({ "name": name }),
                        cx,
                    );
                }
            }
            RemoteNode::NewFolder(mut path) => {
                path.push(name);
                self.remote_edit_call(
                    &plugin_id,
                    &host_id,
                    "project.folder.create",
                    json!({ "path": path }),
                    cx,
                );
            }
        }
    }

    /// 「新建项目」「新建目录」；`path_key` 为空时建在顶层。
    pub(super) fn remote_create_items(
        &self,
        list: Stateful<Div>,
        plugin_id: &str,
        host: &RemoteHost,
        path_key: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if !can_edit(host) {
            return list;
        }
        let ids = || (plugin_id.to_owned(), host.host_id.clone());
        let (pid, hid) = ids();
        let group = split_key(path_key);
        let list = list.child(self.remote_item(
            "remote-menu-new-project",
            ADD,
            None,
            self.t("新建项目", "New project"),
            p,
            cx,
            move |ui, cx| ui.new_remote_project(pid.clone(), hid.clone(), group.clone(), cx),
        ));
        let (pid, hid) = ids();
        let parent = split_key(path_key);
        list.child(self.remote_item(
            "remote-menu-new-folder",
            FOLDER,
            None,
            if path_key.is_empty() {
                self.t("新建目录", "New folder")
            } else {
                self.t("新建子目录", "New subfolder")
            },
            p,
            cx,
            move |ui, cx| {
                let edit = RemoteEdit {
                    plugin_id: pid.clone(),
                    host_id: hid.clone(),
                    node: RemoteNode::NewFolder(parent.clone()),
                };
                ui.begin_remote_edit(edit, String::new(), cx)
            },
        ))
    }

    pub(super) fn remote_folder_edits(
        &self,
        list: Stateful<Div>,
        plugin_id: &str,
        host: &RemoteHost,
        path_key: &str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if !can_edit(host) {
            return list;
        }
        let path = split_key(path_key);
        let look = self
            .remote
            .folders_for(plugin_id, &host.host_id)
            .iter()
            .find(|f| f.path == path)
            .map(|f| (f.icon.clone(), f.color))
            .unwrap_or_default();
        let list =
            self.remote_create_items(list.child(separator(p)), plugin_id, host, path_key, p, cx);
        let list = list.child(self.remote_rename_item(
            plugin_id,
            host,
            RemoteNode::Folder(path.clone()),
            path.last().cloned().unwrap_or_default(),
            p,
            cx,
        ));
        let parent = &path[..path.len().saturating_sub(1)];
        let list = self.remote_shared_edits(
            list,
            plugin_id,
            host,
            Target::Folder(path.clone()),
            parent,
            look,
            p,
            cx,
        );
        let (pid, hid) = (plugin_id.to_owned(), host.host_id.clone());
        list.child(self.remote_item(
            "remote-menu-remove-folder",
            TRASH,
            Some(p.red),
            self.t("解散目录", "Remove folder"),
            p,
            cx,
            move |ui, cx| {
                ui.ask(
                    Confirm::RemoveRemoteFolder {
                        plugin_id: pid.clone(),
                        host_id: hid.clone(),
                        path: path.clone(),
                    },
                    cx,
                )
            },
        ))
    }

    pub(super) fn remote_project_edits(
        &self,
        list: Stateful<Div>,
        plugin_id: &str,
        host: &RemoteHost,
        proj: &RemoteProject,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if !can_edit(host) {
            return list;
        }
        let id = proj.remote_project_id.clone();
        let mut list = list.child(separator(p));
        for (item, glyph, label, duplicate) in [
            (
                "remote-menu-edit",
                SLIDERS,
                self.t("编辑项目", "Edit project"),
                false,
            ),
            (
                "remote-menu-clone",
                LAYERS,
                self.t("克隆项目", "Clone project"),
                true,
            ),
        ] {
            let (pid, hid, id) = (plugin_id.to_owned(), host.host_id.clone(), id.clone());
            list = list.child(
                self.remote_item(item, glyph, None, label, p, cx, move |ui, cx| {
                    ui.edit_remote_project(pid.clone(), hid.clone(), id.clone(), duplicate, cx)
                }),
            );
        }
        list = list.child(self.remote_rename_item(
            plugin_id,
            host,
            RemoteNode::Project(id.clone()),
            proj.name.clone(),
            p,
            cx,
        ));
        let (pid, hid, target) = (
            plugin_id.to_owned(),
            host.host_id.clone(),
            Target::Project(id.clone()),
        );
        let pinned = proj.pinned;
        list = list.child(self.remote_item(
            "remote-menu-pin",
            CHECK,
            None,
            if pinned {
                self.t("取消置顶", "Unpin")
            } else {
                self.t("置顶", "Pin")
            },
            p,
            cx,
            move |ui, cx| {
                ui.remote_patch(&pid, &hid, target.clone(), json!({ "pinned": !pinned }), cx)
            },
        ));
        list = self.remote_shared_edits(
            list,
            plugin_id,
            host,
            Target::Project(id.clone()),
            &proj.group,
            (proj.icon.clone(), proj.color),
            p,
            cx,
        );
        let (pid, hid) = (plugin_id.to_owned(), host.host_id.clone());
        let label = format!("{} · {}", host.label, proj.name);
        list.child(self.remote_item(
            "remote-menu-remove",
            TRASH,
            Some(p.red),
            self.t("移除项目", "Remove project"),
            p,
            cx,
            move |ui, cx| {
                ui.ask(
                    Confirm::RemoveRemoteProject {
                        plugin_id: pid.clone(),
                        host_id: hid.clone(),
                        project_id: id.clone(),
                        label: label.clone(),
                    },
                    cx,
                )
            },
        ))
    }

    fn remote_rename_item(
        &self,
        plugin_id: &str,
        host: &RemoteHost,
        node: RemoteNode,
        name: String,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let edit = RemoteEdit {
            plugin_id: plugin_id.to_owned(),
            host_id: host.host_id.clone(),
            node,
        };
        self.remote_item(
            "remote-menu-rename-node",
            PEN,
            None,
            self.t("重命名", "Rename"),
            p,
            cx,
            move |ui, cx| ui.begin_remote_edit(edit.clone(), name.clone(), cx),
        )
    }

    /// 「移动到」和「外观标记」，点开后在菜单里就地选择。
    #[allow(clippy::too_many_arguments)]
    fn remote_shared_edits(
        &self,
        list: Stateful<Div>,
        plugin_id: &str,
        host: &RemoteHost,
        target: Target,
        current: &[String],
        (icon_key, color): (Option<String>, Option<u32>),
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let open = self.menu.as_ref().and_then(|m| m.remote_open);
        let host_id = &host.host_id;
        // 选中后收起菜单并提交。
        let pick = |id: ElementId, patch: Value| {
            let (pid, hid, target) = (plugin_id.to_owned(), host_id.clone(), target.clone());
            menu_row(id, false, p).on_click(cx.listener(move |ui, _, _, cx| {
                ui.menu = None;
                ui.remote_patch(&pid, &hid, target.clone(), patch.clone(), cx);
                cx.notify();
            }))
        };
        let mut list = list.child(self.remote_expander(
            "remote-menu-move",
            TRANSFER,
            self.t("移动到目录", "Move to folder"),
            MenuOpen::Move,
            open,
            p,
            cx,
        ));
        if open == Some(MenuOpen::Move) {
            let all = folder_paths(
                self.remote.projects_for(plugin_id, host_id),
                self.remote.folders_for(plugin_id, host_id),
            );
            let places = destinations(&target, current, all);
            if places.is_empty() {
                list = list.child(
                    text(self.t("没有其他目录", "No other folder"), 11., p.muted)
                        .px(px(30.))
                        .py(px(4.)),
                );
            }
            let field = match target {
                Target::Project(_) => "group",
                Target::Folder(_) => "parent",
            };
            list = list.children(places.into_iter().enumerate().map(|(i, path)| {
                let label = if path.is_empty() {
                    self.t("顶层", "Top level").to_owned()
                } else {
                    path.join(" / ")
                };
                pick(("remote-menu-dest", i).into(), json!({ field: path }))
                    .pl(px(30.))
                    .child(text(label, 12., p.text).min_w_0().truncate())
            }));
        }
        list = list.child(self.remote_expander(
            "remote-menu-look",
            PALETTE,
            self.t("外观标记", "Appearance"),
            MenuOpen::Look,
            open,
            p,
            cx,
        ));
        if open != Some(MenuOpen::Look) {
            return list;
        }
        let chip = |id: ElementId, on: bool, patch: Value| {
            pick(id, patch)
                .min_h(px(25.))
                .px(px(5.))
                .py(px(0.))
                .border_1()
                .border_color(rgb(if on { p.accent } else { p.bg }))
        };
        let grid = || {
            row()
                .flex_none()
                .flex_wrap()
                .justify_center()
                .gap(px(3.))
                .p(px(4.))
                .bg(rgb(p.bg))
                .rounded_md()
        };
        let colors = NODE_COLORS.into_iter().map(Some).chain([None]);
        let icons = NODE_ICONS.iter().map(|e| Some(e.0)).chain([None]);
        list.child(grid().children(colors.enumerate().map(|(i, value)| {
            let id = ("remote-menu-color", i).into();
            let el = chip(id, color == value, json!({ "color": value }));
            match value {
                Some(c) => el.child(div().size(px(16.)).rounded_full().bg(rgb(c))),
                None => el.child(text(self.t("恢复默认", "Default"), 11., p.sub)),
            }
        })))
        .child(grid().children(icons.enumerate().map(|(i, key)| {
            let id = ("remote-menu-icon", i).into();
            let el = chip(id, icon_key.as_deref() == key, json!({ "icon": key }));
            match key {
                Some(_) => el.child(node_icon(false, None, key, None, p)),
                None => el.child(text(self.t("默认图标", "Default icon"), 11., p.sub)),
            }
        })))
    }

    #[allow(clippy::too_many_arguments)]
    fn remote_expander(
        &self,
        id: &'static str,
        glyph: &'static str,
        label: &'static str,
        kind: MenuOpen,
        open: Option<MenuOpen>,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let shown = open == Some(kind);
        menu_row(id, false, p)
            .child(icon(glyph, 14., p.sub).opacity(0.75))
            .child(text(label, 12., p.text).flex_1())
            .child(icon(if shown { DOWN } else { CHEVRON }, 11., p.muted))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if let Some(menu) = &mut ui.menu {
                    menu.remote_open = (!shown).then_some(kind);
                }
                cx.notify();
            }))
    }
}

/// 只能观看或对方没有声明 `projects.v1` 时不提供编辑入口。
fn can_edit(host: &RemoteHost) -> bool {
    host.supports("projects.v1") && !host.read_only
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::link;
    use std::sync::{Arc, Mutex};

    fn path(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_folder_cannot_be_moved_into_itself_or_where_it_already_is() {
        let all = vec![path(&["A"]), path(&["A", "B"]), path(&["AB"]), path(&["C"])];
        let own = path(&["A"]);
        assert_eq!(
            destinations(&Target::Folder(own.clone()), &[], all.clone()),
            [path(&["AB"]), path(&["C"])]
        );
        assert_eq!(
            destinations(&Target::Project("p".into()), &own, all),
            [path(&[]), path(&["A", "B"]), path(&["AB"]), path(&["C"])]
        );
    }

    #[test]
    fn quick_edits_submit_the_latest_revision() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let plugin = link::fake(move |method, params, _| {
            log.lock().unwrap().push((method.to_owned(), params));
            Ok(link::Reply {
                result: json!({ "project": { "revision": "r7" } }),
                body: Vec::new(),
            })
        });
        let remote = Link::find(&plugin, "h").unwrap();
        patch_project(&remote, "p1", json!({ "color": null })).unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen[0].0, "project.get");
        assert_eq!(seen[1].0, "project.update");
        assert_eq!(seen[1].1["revision"], "r7");
        // `null` 表示清空，不能在提交前丢掉。
        assert!(
            seen[1].1["patch"]
                .as_object()
                .unwrap()
                .contains_key("color")
        );
    }
}
