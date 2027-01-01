//! 侧边面板和文件标签此刻对着哪个项目：本机项目，或某台主机上的远程项目。
//!
//! 选中远程标签时 `Workspace::project` 仍停在上一个本机项目，按它取目录会把远程标签的操作落到
//! 本机仓库，所以两边都可能出现的界面一律用这里的函数。
use super::place::Place;
use crate::{model::Panel, workspace::Workspace};
use gpui::Context;
use std::path::{Path, PathBuf};

/// 从侧栏菜单打开、没有对应终端标签的远程项目。换了标签或本机项目后失效，不必到处清理；
/// 用户重新选中原来的标签或项目时由 `choose`、`focus_tab` 清掉。
pub(crate) struct Pinned {
    place: Place,
    tab: Option<u64>,
    project: Option<u64>,
}

impl Pinned {
    fn holds(&self, tab: Option<u64>, project: Option<u64>) -> bool {
        self.tab == tab && self.project == project
    }
}

impl Workspace {
    pub(crate) fn remote_scope(&self) -> Option<Place> {
        let tab = self.desktop.focus();
        if let Some(pin) = &self.remote.pinned
            && pin.holds(tab, self.project_id())
        {
            return Some(pin.place.clone());
        }
        Some(self.tab(tab?)?.remote.as_ref()?.place())
    }

    /// 项目编号与目录。远程项目的编号固定为 0，目录是虚拟路径。
    pub(crate) fn work_scope(&self) -> Option<(u64, PathBuf)> {
        match self.remote_scope() {
            Some(place) => Some((0, place.path())),
            None => Some((self.project_id()?, self.project_dir()?.to_owned())),
        }
    }

    pub(crate) fn in_work_scope(&self, project: u64, root: &Path) -> bool {
        match self.remote_scope() {
            Some(place) => project == 0 && place.path() == root,
            None => Some(project) == self.project_id() && Some(root) == self.project_dir(),
        }
    }

    /// 界面上显示的项目名。远程项目已被对方取消共享时没有名字。
    pub(crate) fn work_scope_name(&self) -> Option<String> {
        let Some(place) = self.remote_scope() else {
            return self.project().map(|p| p.name.clone());
        };
        let host = self.remote.find_host(&place.plugin_id, &place.host_id)?;
        let project =
            self.remote
                .find_project(&place.plugin_id, &place.host_id, &place.project_id)?;
        Some(format!("{} ({})", project.name, host.label))
    }

    /// 界面上显示的目录。虚拟路径只供内部分流，不能给用户看。
    pub(crate) fn work_scope_path(&self) -> String {
        let Some(place) = self.remote_scope() else {
            return self
                .project_dir()
                .map(|path| path.display().to_string())
                .unwrap_or_default();
        };
        self.remote
            .find_project(&place.plugin_id, &place.host_id, &place.project_id)
            .map(|project| project.display_path.clone())
            .unwrap_or_default()
    }

    /// 打开侧边面板并对准一个远程项目：优先切到它已打开的标签，没有标签时不为此启动终端。
    pub(crate) fn open_remote_panel(&mut self, place: Place, panel: Panel, cx: &mut Context<Self>) {
        let place = place.root();
        let open = self
            .tabs
            .iter()
            .find(|tab| tab.remote.as_ref().is_some_and(|m| m.place() == place))
            .map(|tab| tab.id);
        if self.remote_scope().as_ref() != Some(&place) {
            match open {
                Some(id) => self.focus_tab(id, cx),
                None => {
                    self.remote.pinned = Some(Pinned {
                        place,
                        tab: self.desktop.focus(),
                        project: self.project_id(),
                    });
                }
            }
        }
        self.open_panel(panel, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinned_project_lasts_until_the_tab_or_local_project_changes() {
        let pin = Pinned {
            place: Place {
                plugin_id: "p".into(),
                host_id: "h".into(),
                project_id: "proj".into(),
                rel: String::new(),
            },
            tab: Some(3),
            project: None,
        };
        assert!(pin.holds(Some(3), None));
        assert!(!pin.holds(Some(4), None));
        assert!(!pin.holds(None, None));
        assert!(!pin.holds(Some(3), Some(1)));
    }
}
