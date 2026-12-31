//! 文件树菜单复制的是显示路径，不能用规范化后的 Windows 设备路径替换项目原路径。
use super::{Issue, Listing, allowed_name, list_folder, resolve};
use std::{
    fs,
    path::{Component, Path},
};

pub(super) fn relative(path: &Path) -> Result<String, Issue> {
    if path.as_os_str().is_empty() {
        return Ok(".".to_owned());
    }
    if !path
        .components()
        .all(|part| matches!(part, Component::Normal(name) if allowed_name(name)))
    {
        return Err(Issue::Outside);
    }
    Ok(path
        .to_str()
        .ok_or(Issue::Unsupported)?
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_owned())
}

pub(super) fn absolute(root: &Path, path: &Path) -> Result<String, Issue> {
    if !root.is_absolute() {
        return Err(Issue::Outside);
    }
    join(root.to_str().ok_or(Issue::Unsupported)?, path)
}

/// `root` 可以是另一个系统上的目录，按它自己的分隔符拼接。
pub(super) fn join(root: &str, path: &Path) -> Result<String, Issue> {
    if path.as_os_str().is_empty() {
        return Ok(root.to_owned());
    }
    let separator = if root.contains('\\') { "\\" } else { "/" };
    let base = root.trim_end_matches(['\\', '/']);
    let tail = relative(path)?.replace('/', separator);
    Ok(format!("{base}{separator}{tail}"))
}

const MAX_NODES: usize = 50;

// 仅检查第二层目录是否还有被省略的子项，不为标记截断而枚举、排序整个第三层。
fn has_children(root: &Path, dir: &Path) -> Result<bool, Issue> {
    if crate::remote::place::is_remote(root) {
        return list_folder(root, dir).map(|found| !found.entries.is_empty());
    }
    for item in fs::read_dir(resolve(root, dir)?)?.take(super::MAX_CHILDREN) {
        let item = item?;
        if allowed_name(&item.file_name()) && !super::is_link(&item.metadata()?) {
            return Ok(true);
        }
    }
    Ok(false)
}

struct Tree {
    text: String,
    count: usize,
    limited: bool,
}

impl Tree {
    fn append(&mut self, root: &Path, listing: Listing, prefix: &str) {
        self.limited |= listing.limited;
        let mut rows = listing.entries.into_iter().peekable();
        while let Some(entry) = rows.next() {
            if self.count == MAX_NODES {
                self.limited = true;
                break;
            }
            self.count += 1;
            let last = rows.peek().is_none();
            self.text.push('\n');
            self.text.push_str(prefix);
            self.text.push_str(if last { "└─ " } else { "├─ " });
            self.text.push_str(&entry.name);
            if !entry.folder {
                continue;
            }
            self.text.push('/');
            if prefix.is_empty() && self.count < MAX_NODES {
                match list_folder(root, &entry.relative) {
                    Ok(children) => self.append(root, children, if last { "   " } else { "│  " }),
                    Err(_) => self.limited = true,
                }
            } else if !self.limited {
                self.limited = has_children(root, &entry.relative).unwrap_or(true);
            }
        }
    }
}

/// 后台读取目录名和文件名；结果与浏览器中是否已经展开该目录无关。
pub(super) fn read_tree(root: &Path, project: &str, dir: &Path) -> Result<String, Issue> {
    let mut text = format!("@{project}/");
    if !dir.as_os_str().is_empty() {
        text.push_str(&relative(dir)?);
        text.push('/');
    }
    let mut tree = Tree {
        text,
        count: 0,
        limited: false,
    };
    tree.append(root, list_folder(root, dir)?, "");
    if tree.limited {
        tree.text.push_str("\n... (+more omitted)");
    }
    Ok(tree.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_paths_preserve_root_and_use_forward_slashes_for_relative_paths() {
        let root = if cfg!(windows) {
            Path::new(r"F:\项目 A\")
        } else {
            Path::new("/项目 A/")
        };
        let file = Path::new("src").join("文件 A.rs");
        assert_eq!(relative(&file).unwrap(), "src/文件 A.rs");
        assert_eq!(
            absolute(root, &file).unwrap(),
            root.join(&file).to_str().unwrap()
        );
        assert_eq!(
            absolute(root, Path::new("")).unwrap(),
            root.to_str().unwrap()
        );
        assert_eq!(relative(Path::new("")).unwrap(), ".");
        for path in ["../other", "/other", ".git/config"] {
            assert_eq!(absolute(root, Path::new(path)), Err(Issue::Outside));
        }
    }

    #[test]
    fn ai_tree_is_scoped_sorted_and_marks_omitted_levels() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir_all(root.join("src/tests"))?;
        fs::create_dir_all(root.join(".git/objects"))?;
        fs::write(root.join("README"), "do not copy")?;
        fs::write(root.join("src/main.rs"), "")?;
        fs::write(root.join("src/tests/spec.rs"), "")?;
        assert_eq!(
            read_tree(root, "项目", Path::new("")).unwrap(),
            "@项目/\n├─ src/\n│  ├─ tests/\n│  └─ main.rs\n└─ README\n... (+more omitted)"
        );
        assert_eq!(
            read_tree(root, "项目", Path::new("src")).unwrap(),
            "@项目/src/\n├─ tests/\n│  └─ spec.rs\n└─ main.rs"
        );
        assert_eq!(
            read_tree(root, "项目", Path::new("..")),
            Err(Issue::Outside)
        );
        Ok(())
    }

    #[test]
    fn ai_tree_budget_applies_across_branches() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join("a"))?;
        for i in 0..49 {
            fs::write(root.join(format!("a/{i:02}")), "")?;
        }
        let exact = read_tree(root, "QA", Path::new("")).unwrap();
        assert_eq!(exact.lines().count(), 51);
        assert!(exact.ends_with("   └─ 48"));
        fs::write(root.join("extra"), "")?;
        let clipped = read_tree(root, "QA", Path::new("")).unwrap();
        assert_eq!(clipped.lines().count(), 52);
        assert!(clipped.ends_with("│  └─ 48\n... (+more omitted)"));
        Ok(())
    }
}
