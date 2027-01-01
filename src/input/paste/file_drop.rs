//! Internal tree drags carry project-relative paths, not clipboard attachment data.
use super::{Issue, Tool, Workspace, keys, quote};
use crate::{
    files::{FileDrag, allowed_name},
    layout::Workspan,
    model::Project,
};
use gpui::{Context, Window};
use std::path::{Component, Path};

fn same_folder(a: &Path, b: &Path) -> bool {
    if let (Some((a, left)), Some((b, right))) = (crate::wsl::unc(a), crate::wsl::unc(b)) {
        return a.eq_ignore_ascii_case(&b) && left == right;
    }
    a == b || (cfg!(windows) && a.as_os_str().eq_ignore_ascii_case(b.as_os_str()))
}

fn drag_text(
    drag: &FileDrag,
    source: &Project,
    target: &Project,
    tool: Tool,
    place: Option<&crate::wsl::Place>,
) -> Result<String, Issue> {
    if source.ssh.is_some() || target.ssh.is_some() {
        return Err(Issue::Remote);
    }
    if source.id != drag.project
        || source.path != drag.root
        || !drag.root.is_absolute()
        || drag.entries.is_empty()
    {
        return Err(Issue::Path);
    }
    // The source project's configured CLI owns the drag syntax. A different
    // project can still use it when both projects point to the same folder.
    let local = same_folder(&source.path, &target.path);
    let mut text = String::new();
    for (path, directory) in drag.entries.iter() {
        if path.as_os_str().is_empty()
            || !path
                .components()
                .all(|c| matches!(c, Component::Normal(name) if allowed_name(name)))
        {
            return Err(Issue::Path);
        }
        let raw = if local {
            let anchor = crate::input::ai_path(path, *directory).ok_or(Issue::Path)?;
            match source.default_app() {
                Some(Tool::Codex) => anchor[1..].to_owned(),
                Some(Tool::Claude) => anchor,
                _ => format!("@{}/{}", source.name, &anchor[1..]),
            }
        } else {
            let absolute = source.path.join(path);
            let (mut absolute, separator) = match place {
                Some(place) => (place.translate(&absolute).ok_or(Issue::Path)?, '/'),
                None => (
                    absolute
                        .into_os_string()
                        .into_string()
                        .map_err(|_| Issue::Path)?,
                    std::path::MAIN_SEPARATOR,
                ),
            };
            if *directory {
                absolute.push(separator);
            }
            absolute
        };
        if raw
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return Err(Issue::Path);
        }
        if tool == Tool::Wsl && !local && place.is_none() {
            text.push_str(&quote(Path::new(&raw), tool)?);
        } else if tool.is_shell()
            && raw
                .chars()
                .any(|c| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '@' | ':')))
        {
            let shell = if tool == Tool::Wsl { Tool::Sh } else { tool };
            text.push_str(&quote(Path::new(&raw), shell)?);
        } else {
            text.push_str(&raw);
        }
        text.push(' ');
        if text.len() > 1024 * 1024 {
            return Err(Issue::Path);
        }
    }
    Ok(text)
}

// Re-check the hit pane after focusing: a cross-project split can restore a
// different layout. Never fall back to whichever terminal is active then.
fn accepts_drop(layout: &Workspan, hit: u64, active: Option<u64>) -> bool {
    layout.visible(hit) && layout.focus == Some(hit) && active == Some(hit)
}

fn external_text(
    paths: &[std::path::PathBuf],
    tool: Tool,
    place: Option<&crate::wsl::Place>,
) -> Result<String, Issue> {
    if paths.is_empty() {
        return Err(Issue::Path);
    }
    let mut text = String::new();
    for path in paths {
        if !path.is_absolute() {
            return Err(Issue::Path);
        }
        let (path, shell) = match place {
            Some(place) => (
                Path::new(&place.translate(path).ok_or(Issue::Path)?).to_owned(),
                Tool::Sh,
            ),
            None => (
                path.clone(),
                if tool.is_shell() || tool == Tool::Wsl {
                    tool
                } else if cfg!(target_os = "macos") {
                    Tool::Sh
                } else {
                    Tool::PowerShell
                },
            ),
        };
        let raw = path.to_str().ok_or(Issue::Path)?;
        if raw.chars().any(char::is_control) {
            return Err(Issue::Path);
        }
        let formatted = quote(&path, shell)?;
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&formatted);
        if text.len() > 1024 * 1024 {
            return Err(Issue::Path);
        }
    }
    Ok(text)
}

impl Workspace {
    pub(crate) fn drop_terminal_paths(
        &mut self,
        id: u64,
        paths: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.visible(id) || self.restoring || !self.preedit.is_empty() {
            return;
        }
        let Some(tab) = self.tab(id) else { return };
        let (tool, place) = {
            let Some(session) = tab.session() else { return };
            if tab.parked || !tab.live() || tab.is_plugin() || tab.paste.busy {
                return;
            }
            (tab.tool, session.wsl.clone())
        };
        let text = match external_text(paths, tool, place.as_ref()) {
            Ok(text) => text,
            Err(issue) => {
                self.show(issue.message(self.lang()), cx);
                return;
            }
        };
        window.focus(&self.focus, cx);
        self.focus_tab(id, cx);
        if !self
            .current()
            .is_some_and(|layout| accepts_drop(layout, id, self.paste_target()))
            || !self
                .session(id)
                .is_some_and(|session| session.input(keys::paste(&text, session.mode())))
        {
            self.show(Issue::Closed.message(self.lang()), cx);
        }
        cx.notify();
    }

    pub(crate) fn drop_terminal_files(
        &mut self,
        id: u64,
        drag: &FileDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.files_draggable()
            || !self.visible(id)
            || self.restoring
            || self.commands.is_some()
            || self.tree_edit.is_some()
            || self.find.is_some()
            || self.files.loading_document
            || !self.preedit.is_empty()
        {
            return;
        }
        let Some(tab) = self.tab(id) else {
            return;
        };
        let (Some(source), Some(target)) = (self.project(), self.prefs.project(tab.project)) else {
            return;
        };
        let result = if tab.parked || !tab.live() || tab.session().is_none() {
            Err(Issue::Closed)
        } else if tab.is_plugin() {
            Err(Issue::Plugin)
        } else if tab.paste.busy {
            Err(Issue::Busy)
        } else {
            drag_text(
                drag,
                source,
                target,
                tab.tool,
                tab.session().and_then(|s| s.wsl.as_ref()),
            )
        };
        let text = match result {
            Ok(text) => text,
            Err(issue) => {
                self.show(issue.message(self.lang()), cx);
                return;
            }
        };
        window.focus(&self.focus, cx);
        self.focus_tab(id, cx);
        if !self
            .current()
            .is_some_and(|layout| accepts_drop(layout, id, self.paste_target()))
            || !self
                .session(id)
                .is_some_and(|s| s.input(keys::paste(&text, s.mode())))
        {
            self.show(Issue::Closed.message(self.lang()), cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::term::TermMode;
    use std::path::PathBuf;

    fn project(id: u64, name: &str) -> Project {
        let root = if cfg!(windows) { r"D:\work" } else { "/work" };
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "path": Path::new(root).join(name)
        }))
        .unwrap()
    }

    fn selection(source: &Project) -> FileDrag {
        FileDrag {
            project: source.id,
            root: source.path.clone(),
            entries: vec![("src/文.md".into(), false), ("dir".into(), true)].into(),
        }
    }

    #[test]
    fn multi_selection_uses_source_cli_and_preserves_trailing_space_without_enter() {
        let mut source = project(1, "示例");
        let other = project(2, "示例");
        let drag = selection(&source);
        for (tool, expected) in [
            (Some(Tool::Codex), "src/文.md dir/ "),
            (Some(Tool::Claude), "@src/文.md @dir/ "),
            (None, "@示例/src/文.md @示例/dir/ "),
        ] {
            source.tool = tool;
            let text = drag_text(&drag, &source, &other, Tool::Codex, None).unwrap();
            assert_eq!(text, expected);
            for mode in [TermMode::empty(), TermMode::BRACKETED_PASTE] {
                let bytes = keys::paste(&text, mode);
                assert!(!bytes.contains(&b'\r') && !bytes.contains(&b'\n'));
            }
        }
    }

    #[test]
    fn only_the_hit_pane_receives_a_drop_after_focus_and_cross_project_switch() {
        use crate::layout::{Desktop, Edge};
        let mut desktop = Desktop::default();
        desktop.add(11, true);
        desktop.add(22, true);
        let pane = desktop.leaf(11).unwrap().id;
        assert!(desktop.place(22, pane, Some(Edge::Right), None));
        desktop.activate(11);
        assert!(!accepts_drop(desktop.current().unwrap(), 22, Some(11)));
        desktop.activate(22);
        assert!(accepts_drop(desktop.current().unwrap(), 22, Some(22)));
        assert!(!accepts_drop(desktop.current().unwrap(), 22, None));
        desktop.add(33, true);
        let right = desktop.leaf(22).unwrap().id;
        assert!(desktop.place(33, right, Some(Edge::Bottom), None));
        assert!(accepts_drop(desktop.current().unwrap(), 33, Some(33)));
        assert!(!accepts_drop(desktop.current().unwrap(), 22, Some(22)));
        desktop.remove(22);
        assert!(!accepts_drop(desktop.current().unwrap(), 22, Some(22)));
        let source = project(1, "a");
        let target = project(2, "b");
        let drag = selection(&source);
        let absolute = drag_text(&drag, &source, &target, Tool::Claude, None).unwrap();
        assert!(absolute.starts_with(source.path.to_str().unwrap()));
        assert_eq!(
            drag_text(
                &drag,
                &source,
                &Project {
                    ssh: Some("legacy".into()),
                    ..target
                },
                Tool::Claude,
                None,
            ),
            Err(Issue::Remote)
        );
    }

    #[test]
    fn shell_drag_quotes_spaces_and_wsl_converts_only_cross_project_paths() {
        crate::wsl::mounts::fixture();
        let mut source = project(1, "a");
        source.tool = Some(Tool::Codex);
        let mut drag = selection(&source);
        drag.entries = vec![("file name.txt".into(), false)].into();
        assert_eq!(
            drag_text(&drag, &source, &source, Tool::Cmd, None).unwrap(),
            "\"file name.txt\" "
        );
        assert_eq!(
            drag_text(&drag, &source, &source, Tool::Wsl, None).unwrap(),
            "'file name.txt' "
        );
        #[cfg(windows)]
        assert_eq!(
            drag_text(&drag, &source, &project(2, "b"), Tool::Wsl, None).unwrap(),
            "'/mnt/d/work/a/file name.txt' "
        );
    }

    #[cfg(windows)]
    #[test]
    fn programs_inside_a_distribution_receive_linux_paths() {
        crate::wsl::mounts::fixture();
        let mut source = project(1, "a");
        let mut drag = selection(&source);
        drag.entries = vec![("file name.txt".into(), false)].into();
        let place = crate::wsl::Place {
            distro: Some("Debian".into()),
            dir: "/srv/app".into(),
        };
        let target = project(2, "b");
        let text = drag_text(&drag, &source, &target, Tool::Claude, Some(&place)).unwrap();
        assert!(text.contains("/mnt/d/work/a/file name.txt"), "{text}");
        // 其他发行版的文件在这里不可见，不能给出错误路径。
        source.path = r"\\wsl.localhost\Ubuntu\srv\a".into();
        let mut drag = selection(&source);
        drag.entries = vec![("x.txt".into(), false)].into();
        assert_eq!(
            drag_text(&drag, &source, &target, Tool::Claude, Some(&place)),
            Err(Issue::Path)
        );
        let same = Path::new(r"\\wsl$\ubuntu\srv\a");
        assert!(same_folder(&source.path, same));
        assert!(!same_folder(
            &source.path,
            Path::new(r"\\wsl$\ubuntu\srv\A")
        ));
    }

    #[test]
    fn external_drops_keep_absolute_paths_and_quote_for_target_shell() {
        let paths = vec![
            PathBuf::from(if cfg!(windows) {
                r"D:\项目 1\a'b.txt"
            } else {
                "/tmp/项目 1/a'b.txt"
            }),
            PathBuf::from(if cfg!(windows) {
                r"D:\项目 1\b.txt"
            } else {
                "/tmp/项目 1/b.txt"
            }),
        ];
        let text = external_text(&paths, Tool::Claude, None).unwrap();
        assert!(text.contains("项目 1"));
        assert!(text.contains("b.txt"));
        assert!(text.starts_with(if cfg!(windows) { "'D:" } else { "'/tmp/" }));
        assert_eq!(
            external_text(&[PathBuf::from("relative.txt")], Tool::Claude, None),
            Err(Issue::Path)
        );
    }

    #[test]
    fn reject_stale_nested_or_control_paths_as_a_whole() {
        let mut source = project(1, "a");
        let mut drag = selection(&source);
        for bad in ["../secret", ".git/config", "a\nrun", "x\r", "a\u{1b}b"] {
            drag.entries = vec![("ok".into(), false), (bad.into(), false)].into();
            assert_eq!(
                drag_text(&drag, &source, &source, Tool::Cmd, None),
                Err(Issue::Path)
            );
        }
        let drag = selection(&source);
        source.name = "x\nrun".into();
        assert_eq!(
            drag_text(&drag, &source, &source, Tool::Cmd, None),
            Err(Issue::Path)
        );
        source.path.push("other");
        assert_eq!(
            drag_text(&drag, &source, &source, Tool::Cmd, None),
            Err(Issue::Path)
        );
    }
}
