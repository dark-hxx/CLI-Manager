//! 右键忽略属于项目偏好；根 .gitignore 只影响文件树的显示，不写入磁盘。
use super::{Issue, allowed_name, read_text};
use ::ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

type Paths = BTreeMap<u64, BTreeSet<PathBuf>>;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(from = "Paths")]
pub(crate) struct Ignored(Paths);

fn valid(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(name) if allowed_name(name)))
}

impl From<Paths> for Ignored {
    fn from(mut paths: Paths) -> Self {
        paths.retain(|_, entries| {
            entries.retain(|path| valid(path));
            !entries.is_empty()
        });
        Self(paths)
    }
}

impl Ignored {
    pub(crate) fn import_paths(&mut self, project: u64, paths: &[serde_json::Value]) -> usize {
        let mut added = 0;
        for path in paths
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(Path::new)
        {
            if valid(path) && self.0.entry(project).or_default().insert(path.to_owned()) {
                added += 1;
            }
        }
        added
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn remove(&mut self, project: u64) {
        self.0.remove(&project);
    }

    pub(super) fn is_manual(&self, project: u64, path: &Path) -> bool {
        self.0
            .get(&project)
            .is_some_and(|paths| paths.contains(path))
    }

    pub(super) fn contains(&self, project: u64, path: &Path) -> bool {
        self.0
            .get(&project)
            .is_some_and(|paths| path.ancestors().any(|ancestor| paths.contains(ancestor)))
    }

    pub(super) fn set(&mut self, project: u64, path: &Path, ignored: bool) -> Result<(), Issue> {
        if !valid(path) {
            return Err(Issue::Outside);
        }
        if ignored {
            self.0.entry(project).or_default().insert(path.to_owned());
        } else if let Some(paths) = self.0.get_mut(&project) {
            paths.remove(path);
            if paths.is_empty() {
                self.remove(project);
            }
        }
        Ok(())
    }
}

// 与原版 fileExplorerIgnore 的缺省规则对齐。可读但为空的 .gitignore 也应覆盖整组默认值。
const FALLBACK: &str = "
    .git/ .hg/ .svn/ .idea/ .vscode/ .vscode-test/
    node_modules/ bower_components/ .pnpm-store/ .yarn/
    dist/ build/ out/ output/ .output/ target/ coverage/ htmlcov/
    .next/ .nuxt/ .svelte-kit/ .turbo/ .vite/ .parcel-cache/ .cache/ cache/
    __pycache__/ .pytest_cache/ .mypy_cache/ .ruff_cache/ .venv/ venv/
    .DS_Store Thumbs.db desktop.ini *.log *.tmp *.temp *.swp *.swo *~
    .env.local .env.*.local
";

#[derive(Default)]
pub(super) struct Rules(Option<Gitignore>);

pub(super) fn collapsed(name: &str) -> bool {
    const EXCLUDED: &str = "
        node_modules bower_components vendor pods carthage deps dist build out output
        target bin obj debug release x64 x86 coverage htmlcov reports artifacts
        storybook-static cache venv env __pycache__ site-packages packages nbproject
        wheels egg-info tmp temp logs log generated deriveddata";
    name.starts_with('.')
        || EXCLUDED
            .split_ascii_whitespace()
            .any(|v| v.eq_ignore_ascii_case(name))
}

impl Rules {
    pub(super) fn load(root: &Path) -> Self {
        let mut builder = GitignoreBuilder::new("");
        let _ = builder.case_insensitive(cfg!(windows));
        // 使用文件预览的路径检查和读取上限，不让匹配库自行扫描父目录或全局配置。
        match read_text(root, Path::new(".gitignore")) {
            Ok(document) => {
                for line in document.raw.trim_start_matches('\u{feff}').lines() {
                    let _ = builder.add_line(None, line);
                }
            }
            Err(_) => {
                for line in FALLBACK.split_ascii_whitespace() {
                    let _ = builder.add_line(None, line);
                }
            }
        }
        Self(builder.build().ok())
    }

    pub(super) fn contains(&self, path: &Path, folder: bool) -> bool {
        let Some(rules) = &self.0 else { return false };
        // 文件的否定规则不能复活整棵已被排除的父目录。
        path.ancestors()
            .take_while(|p| !p.as_os_str().is_empty())
            .any(|p| rules.matched(p, folder || p != path).is_ignore())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Settings;
    use std::fs;

    #[test]
    fn manual_paths_are_scoped_persistent_and_do_not_write_gitignore() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let config = root.join("workspace.json");
        let gitignore = root.join(".gitignore");
        fs::write(&gitignore, "logs/\n")?;
        let mut prefs = Settings::default();
        let project = prefs.select(root.to_owned());
        let parent = Path::new("目录 A");
        let child = parent.join("child");
        prefs.file_ignored.set(project, parent, true).unwrap();
        prefs.file_ignored.set(project, parent, true).unwrap();
        prefs.save(&config)?;
        let mut loaded = Settings::load(&config)?;
        let paths = &mut loaded.file_ignored;
        assert!(paths.is_manual(project, parent));
        assert!(!paths.is_manual(project, &child));
        assert!(paths.contains(project, &child));
        assert!(!paths.contains(project, Path::new("目录 AB")));
        assert!(!paths.contains(project + 1, parent));
        paths.set(project, &child, true).unwrap();
        paths.set(project, parent, false).unwrap();
        assert!(!paths.contains(project, parent));
        assert!(paths.contains(project, &child));
        loaded.remove(project);
        assert!(loaded.file_ignored.is_empty());
        assert_eq!(fs::read_to_string(gitignore)?, "logs/\n");
        Ok(())
    }

    #[test]
    fn invalid_preferences_cannot_target_root_or_metadata() {
        let mut paths: Ignored =
            serde_json::from_str(r#"{"1":["../outside",".git","", "safe","safe"]}"#).unwrap();
        for invalid in [
            "",
            ".",
            "/root",
            "../outside",
            "dir/../other",
            ".git",
            "dir/.Git",
        ] {
            assert_eq!(paths.set(1, Path::new(invalid), true), Err(Issue::Outside));
        }
        paths.set(1, Path::new("safe"), false).unwrap();
        assert!(paths.is_empty());
    }

    #[test]
    fn root_rules_replace_defaults_and_respect_parent_exclusion() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let ignore = root.join(".gitignore");
        let rules = Rules::load(root);
        assert!(rules.contains(Path::new("src/target/file"), false));
        assert!(!rules.contains(Path::new("src/target"), false));
        assert!(rules.contains(Path::new(".env.dev.local"), false));
        fs::write(&ignore, "")?;
        assert!(!Rules::load(root).contains(Path::new("target"), true));
        fs::write(
            &ignore,
            "\u{feff}/artifacts/\r\n*.o\r\n!keep.o\r\n!artifacts/ok\r\n",
        )?;
        let rules = Rules::load(root);
        assert!(rules.contains(Path::new("artifacts/ok"), false));
        assert!(!rules.contains(Path::new("sub/artifacts"), true));
        assert!(rules.contains(Path::new("sub/log.o"), false));
        assert!(!rules.contains(Path::new("sub/keep.o"), false));
        assert_eq!(rules.contains(Path::new("log.O"), false), cfg!(windows));
        assert!(!rules.contains(Path::new("target"), true));
        fs::write(&ignore, vec![b'a'; super::super::MAX_BYTES + 1])?;
        assert!(Rules::load(root).contains(Path::new("target"), true));
        Ok(())
    }
}
