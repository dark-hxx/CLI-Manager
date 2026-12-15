use super::reader::Group;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct FileTree {
    pub rows: Vec<Entry>,
    pub folded: HashSet<(Option<Group>, PathBuf)>,
}

pub(super) enum Entry {
    Group(Group, usize),
    Folder {
        group: Option<Group>,
        path: PathBuf,
        depth: usize,
        count: usize,
    },
    File(usize, usize),
}

impl FileTree {
    // 工作区按暂存区分组，提交详情只含一棵树。排序后相同父目录的条目相邻。
    pub fn append_tree(&mut self, group: Option<Group>, files: &mut [(usize, &Path)]) {
        files.sort_by(|a, b| a.1.cmp(b.1));
        let mut stack: Vec<(PathBuf, usize)> = Vec::new();
        for &(i, file) in files.iter() {
            let mut path = PathBuf::new();
            let mut depth = 0;
            let mut hidden = false;
            if let Some(parent) = file.parent() {
                for part in parent.components().take(24) {
                    path.push(part);
                    if stack.get(depth).is_none_or(|(name, _)| *name != path) {
                        stack.truncate(depth);
                        stack.push((path.clone(), self.rows.len()));
                        self.rows.push(Entry::Folder {
                            group,
                            path: path.clone(),
                            depth,
                            count: 0,
                        });
                    }
                    if let Entry::Folder { count, .. } = &mut self.rows[stack[depth].1] {
                        *count += 1;
                    }
                    depth += 1;
                    if self.folded.contains(&(group, path.clone())) {
                        hidden = true;
                        break;
                    }
                }
            }
            stack.truncate(depth);
            if !hidden {
                self.rows.push(Entry::File(i, depth));
            }
        }
    }
}

#[test]
fn commit_tree_keeps_nested_counts_and_original_file_indices() {
    let mut tree = FileTree::default();
    let mut files = [
        (0, Path::new("src/view/b.rs")),
        (1, Path::new("LICENSE")),
        (2, Path::new("src/view/a.rs")),
        (3, Path::new("src/lib.rs")),
    ];
    tree.append_tree(None, &mut files);
    assert!(matches!(
        &tree.rows[..],
        [
            Entry::File(1, 0),
            Entry::Folder { count: 3, .. },
            Entry::File(3, 1),
            Entry::Folder { count: 2, .. },
            Entry::File(2, 2),
            Entry::File(0, 2)
        ]
    ));
    tree.folded.insert((None, "src/view".into()));
    tree.rows.clear();
    tree.append_tree(None, &mut files);
    assert_eq!(tree.rows.len(), 4);
    assert!(matches!(tree.rows[3], Entry::Folder { count: 2, .. }));
}
