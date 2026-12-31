//! Filesystem observations are hints, not authority. Resolve paths again on the
//! worker and merge only into the same open document / tree generation.
use super::{editor::Key, pane::Payload, *};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, atomic::AtomicBool},
};

pub(super) use text_buffer::FileStamp as Stamp;

impl Stamp {
    fn probe(key: &Key) -> Result<Option<Self>, Issue> {
        if let Some(place) = Place::parse(&key.root) {
            return remote::probe(&place, &key.path);
        }
        let Some(path) = resolve_existing(&key.root, &key.path)? else {
            return Ok(None);
        };
        if !path.symlink_metadata()?.is_file() {
            return Err(Issue::Outside);
        }
        Self::inspect(&text_buffer::open_read(&path, false)?).map(Some)
    }

    pub(super) fn observe(key: &Key) -> Result<Self, Issue> {
        Self::probe(key)?.ok_or(Issue::Unavailable)
    }
}

#[derive(Default)]
pub(super) struct Changes {
    paths: HashSet<PathBuf>,
    full: bool,
    pub(super) git: bool,
    pub(super) lost_events: bool,
}

impl Changes {
    pub(super) fn add(&mut self, path: &Path) {
        if !self.full {
            self.paths.insert(transfer::key(path));
            if self.paths.len() > 256 {
                self.all();
            }
        }
    }

    pub(super) fn all(&mut self) {
        self.full = true;
        self.paths.clear();
    }

    pub(super) fn lost(&mut self) {
        self.all();
        self.lost_events = true;
    }

    pub(super) fn empty(&self) -> bool {
        !self.full && self.paths.is_empty() && !self.git
    }

    fn affects(&self, path: &Path) -> bool {
        self.full
            || transfer::key(path)
                .ancestors()
                .any(|p| self.paths.contains(p))
    }
}

// A collapsed or compressed directory has one row. Preserve expanded ancestors
// when a new sibling splits a compressed chain, and reuse unaffected children.
fn refresh_tree(
    root: &Path,
    rows: Vec<Entry>,
    changes: &Changes,
    reveal: Option<&Path>,
) -> Result<Listing, Issue> {
    let mut expanded = HashSet::new();
    let mut cached: HashMap<PathBuf, Vec<Entry>> = HashMap::new();
    let mut parents = vec![PathBuf::new()];
    let affected: HashSet<_> = changes
        .paths
        .iter()
        .flat_map(|path| path.ancestors().skip(1))
        .collect();
    for entry in rows {
        parents.truncate(entry.depth + 1);
        let parent = parents.get(entry.depth).ok_or(Issue::Changed)?;
        let folder = if entry.folder && entry.expanded {
            for ancestor in entry.relative.ancestors().take_while(|p| *p != parent) {
                expanded.insert(ancestor.to_owned());
            }
            Some(entry.relative.clone())
        } else {
            None
        };
        if !changes.full && entry.depth > 0 {
            if let Some(children) = cached.get_mut(parent) {
                children.push(entry);
            } else if !affected.contains(transfer::key(parent).as_path())
                && !changes.affects(parent)
            {
                cached.insert(parent.clone(), vec![entry]);
            }
        }
        if let Some(folder) = folder {
            parents.push(folder);
        }
    }
    let listing = list_folder(root, Path::new(""))?;
    let mut limited = listing.limited;
    let mut entries = Vec::new();
    let mut pending = listing.entries;
    pending.reverse();
    while let Some(mut entry) = pending.pop() {
        let on_path =
            reveal.is_some_and(|path| path != entry.relative && path.starts_with(&entry.relative));
        if (on_path || expanded.contains(&entry.relative)) && entry.folder {
            let start = entry.relative.clone();
            let result = if on_path {
                list_folder(root, &start).map(|listing| (start.clone(), listing))
            } else if let Some(children) = cached.remove(&start) {
                Ok((
                    start.clone(),
                    Listing {
                        entries: children,
                        limited: false,
                    },
                ))
            } else {
                read_branch(root, &start)
            };
            if let Ok((leaf, listing)) = result {
                limited |= listing.limited;
                if entries.len() + pending.len() + listing.entries.len() + 1 > MAX_ROWS {
                    limited = true;
                } else {
                    if leaf != start {
                        for part in leaf.strip_prefix(&start).map_err(|_| Issue::Outside)? {
                            entry.name.push('/');
                            entry.name.push_str(&part.to_string_lossy());
                        }
                        entry.relative = leaf;
                    }
                    entry.expanded = !listing.entries.is_empty();
                    for mut child in listing.entries.into_iter().rev() {
                        child.depth = entry.depth + 1;
                        pending.push(child);
                    }
                }
            }
        }
        entries.push(entry);
    }
    Ok(Listing { entries, limited })
}

pub(super) fn reveal(root: &Path, target: &Path, expanded: Vec<Entry>) -> Result<Listing, Issue> {
    if target.as_os_str().is_empty()
        || !target
            .components()
            .all(|c| matches!(c, Component::Normal(name) if allowed_name(name)))
    {
        return Err(Issue::Outside);
    }
    let changes = Changes {
        full: true,
        ..Default::default()
    };
    refresh_tree(root, expanded, &changes, Some(target))
}

struct Tab {
    key: Key,
    opened: u64,
    stamp: Option<Stamp>,
    active: bool,
    dirty: bool,
    cold: bool,
    dormant: bool,
}

enum Update {
    Remove,
    Invalidate,
    Reload(Result<Payload, Issue>, Stamp),
    Conflict,
}

impl Tab {
    fn check(&self) -> Option<Update> {
        let stamp = Stamp::probe(&self.key).ok()?;
        if stamp == self.stamp && stamp.is_some() {
            return None;
        }
        if self.dirty {
            return Some(Update::Conflict);
        }
        let Some(stamp) = stamp else {
            return Some(Update::Remove);
        };
        if self.cold {
            return None;
        }
        if !self.active && (self.dormant || picture::is_image(&self.key.path)) {
            return Some(Update::Invalidate);
        }
        let payload = Payload::load(&self.key);
        let stamp = match &payload {
            Ok(Payload::Text(buffer)) => buffer.original.stamp,
            _ => stamp,
        };
        Some(Update::Reload(payload, stamp))
    }
}

pub(super) struct Plan {
    serial: u64,
    root: PathBuf,
    rows: Option<Vec<Entry>>,
    search: Option<Arc<AtomicBool>>,
    tabs: Vec<Tab>,
    changes: Changes,
}

pub(super) struct Refresh {
    serial: u64,
    tree: Option<Result<Listing, Issue>>,
    rules: Option<ignore::Rules>,
    search: Option<Listing>,
    tabs: Vec<(Tab, Update)>,
}

impl Plan {
    pub(super) fn read(self) -> Refresh {
        let rules = (self.rows.is_some() && self.changes.affects(Path::new(".gitignore")))
            .then(|| ignore::Rules::load(&self.root));
        let tree = self
            .rows
            .map(|rows| refresh_tree(&self.root, rows, &self.changes, None));
        let tabs = self
            .tabs
            .into_iter()
            .filter_map(|t| t.check().map(|change| (t, change)))
            .collect();
        let search = self
            .search
            .and_then(|cancel| operations::search_index(&self.root, &cancel).ok());
        Refresh {
            serial: self.serial,
            tree,
            rules,
            search,
            tabs,
        }
    }
}

impl Files {
    pub(super) fn expanded_rows(&self) -> Vec<Entry> {
        self.tree.iter().filter(|e| e.expanded).cloned().collect()
    }

    fn accept_tab(&mut self, tab: Tab, change: Update) -> bool {
        let Some(doc) = self.drafts.get_mut(&tab.key) else {
            return false;
        };
        if doc.opened != tab.opened || doc.stamp != tab.stamp || doc.saving() {
            return false;
        }
        let active = self.active_draft.as_ref() == Some(&tab.key);
        if doc.dirty() {
            if let Some(d) = doc.draft_mut()
                && d.error.is_none()
            {
                d.error = Some(Issue::Changed);
                return true;
            }
            return false;
        }
        match change {
            Update::Remove => {
                self.drafts.remove(&tab.key);
                if active {
                    self.leave_pane();
                }
            }
            Update::Invalidate if !active => doc.release(false),
            Update::Reload(payload, stamp) if !doc.cold() => {
                if doc.refresh(payload).is_err() {
                    return false;
                }
                doc.stamp = Some(stamp);
                if active && let Some(preview) = &mut self.preview {
                    if let Some(d) = doc.draft() {
                        preview.reload(&d.buffer.text[d.buffer.lines[0].start..]);
                    } else {
                        self.preview = None;
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn accept_tree(&mut self, result: Result<Listing, Issue>) -> bool {
        match result {
            Ok(list) => {
                let recovered = self.error.take().is_some();
                if self.tree == list.entries {
                    return recovered;
                }
                self.tree = list.entries;
                let present: HashSet<_> = self.tree.iter().map(|e| &e.relative).collect();
                self.marked.retain(|path| present.contains(path));
                self.selected = self.selected.take().filter(|path| present.contains(path));
                true
            }
            Err(issue) => self.error.replace(issue) != Some(issue),
        }
    }
}

impl Workspace {
    fn can_refresh(&self, cx: &Context<Self>) -> bool {
        !self.files.writing
            && self.files.pending.is_none()
            && !self.files.loading_document
            && !self.files.naming()
            && !self.files.editor.as_ref().is_some_and(FileEdit::indexing)
            && self.confirm.is_none()
            && !cx.has_active_drag()
            && self.preedit.is_empty()
    }

    pub(super) fn plan_refresh(
        &mut self,
        changes: Changes,
        cx: &mut Context<Self>,
    ) -> Option<Plan> {
        if !self.can_refresh(cx) {
            self.defer_file_refresh();
            return None;
        }
        // Git 面板开着时自己会定时读取远程状态，不重复请求。
        if self.polled_git_root().is_none() {
            self.refresh_local_git(cx);
        }
        if !changes.full && changes.paths.is_empty() {
            return None;
        }
        let (project, root) = self.work_scope()?;
        let mut tabs = Vec::new();
        for (key, doc) in &self.files.drafts {
            if key.project != project || key.root != root || !changes.affects(&key.path) {
                continue;
            }
            if doc.saving() {
                self.defer_file_refresh();
                continue;
            }
            tabs.push(Tab {
                key: key.clone(),
                opened: doc.opened,
                stamp: doc.stamp,
                active: self.files.active_draft.as_ref() == Some(key),
                dirty: doc.dirty(),
                cold: doc.cold(),
                dormant: doc.draft().is_none(),
            });
        }
        if tabs.is_empty() && !self.in_files() {
            return None;
        }
        Some(Plan {
            serial: self.files.serial,
            root,
            rows: self.in_files().then(|| {
                if changes.full {
                    self.files.expanded_rows()
                } else {
                    self.files.tree.clone()
                }
            }),
            search: self.files.editor.as_ref().and_then(FileEdit::search_cancel),
            tabs,
            changes,
        })
    }

    pub(super) fn apply_refresh(&mut self, result: Refresh, cx: &mut Context<Self>) {
        if self.files.serial != result.serial || !self.can_refresh(cx) {
            self.defer_file_refresh();
            return;
        }
        let mut notify = false;
        if self.in_files() {
            if let Some(tree) = result.tree {
                notify |= self.files.accept_tree(tree);
            }
            if let Some(rules) = result.rules {
                self.files.rules = rules;
                notify = true;
            }
            if let (Some(edit), Some(index)) = (&mut self.files.editor, result.search) {
                edit.update_search(index);
                notify = true;
            }
        }
        let mut resume = false;
        for (tab, change) in result.tabs {
            if matches!(change, Update::Invalidate)
                && self.files.active_draft.as_ref() == Some(&tab.key)
            {
                self.defer_file_refresh();
                continue;
            }
            let active = self.files.active_draft.is_some();
            notify |= self.files.accept_tab(tab, change);
            resume |= active && self.files.active_draft.is_none();
        }
        if resume {
            self.resume_file_pane(cx);
        }
        if notify {
            self.files.reclaim_documents();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pane::Document;

    fn open(root: &Path) -> (Files, Tab) {
        let key = Key {
            project: 1,
            root: root.into(),
            path: "demo.txt".into(),
        };
        fs::write(root.join(&key.path), "before").unwrap();
        let mut doc = Document::from_payload(1, Payload::load(&key)).unwrap();
        let stamp = Some(Stamp::observe(&key).unwrap());
        doc.stamp = stamp;
        let mut files = Files::default();
        files.drafts.insert(key.clone(), doc);
        files.active_draft = Some(key.clone());
        (
            files,
            Tab {
                key,
                stamp,
                opened: 1,
                active: true,
                dirty: false,
                cold: false,
                dormant: false,
            },
        )
    }

    #[test]
    fn external_edits_reload_clean_tabs_but_never_replace_newer_input() {
        let dir = tempfile::tempdir().unwrap();
        let (mut files, tab) = open(dir.path());
        let path = dir.path().join(&tab.key.path);
        fs::write(&path, "external").unwrap();
        let update = tab.check().unwrap();
        assert!(files.accept_tab(tab, update));
        let draft = files.current_draft().unwrap();
        assert_eq!(draft.buffer.text, "external");
        assert!(!draft.buffer.dirty());
        let (mut files, tab) = open(dir.path());
        fs::write(&path, "different").unwrap();
        let update = tab.check().unwrap();
        files.draft_mut().unwrap().buffer.edit("typing").unwrap();
        assert!(files.accept_tab(tab, update));
        let draft = files.current_draft().unwrap();
        assert!(draft.buffer.text.contains("typing"));
        assert_eq!(draft.error, Some(Issue::Changed));
        assert_eq!(fs::read_to_string(path).unwrap(), "different");
    }

    #[test]
    fn removed_files_close_only_the_matching_clean_incarnation() {
        for reopen in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (mut files, tab) = open(dir.path());
            fs::remove_file(dir.path().join(&tab.key.path)).unwrap();
            let update = tab.check().unwrap();
            if reopen {
                files.drafts.get_mut(&tab.key).unwrap().opened += 1;
            }
            assert_eq!(files.accept_tab(tab, update), !reopen);
            assert_eq!(files.active_draft.is_some(), reopen);
        }
    }

    #[test]
    fn incremental_refresh_splits_compact_folders_and_preserves_selection() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/keep"), "ok").unwrap();
        let mut files = Files {
            tree: list_folder(root, Path::new("")).unwrap().entries,
            ..Default::default()
        };
        let (leaf, listing) = read_branch(root, Path::new("a")).unwrap();
        files
            .add_entries(Path::new("a"), &leaf, listing.entries)
            .unwrap();
        assert_eq!(files.tree[0].name, "a/b");
        files.selected = Some("a/b/keep".into());
        files.marked.insert("a/b/keep".into());
        fs::write(root.join("a/new"), "ok").unwrap();
        let mut changes = Changes::default();
        changes.add(Path::new("a/new"));
        let result = refresh_tree(root, files.tree.clone(), &changes, None);
        assert!(files.accept_tree(result));
        assert_eq!(
            files
                .tree
                .iter()
                .map(|e| (&*e.name, e.depth))
                .collect::<Vec<_>>(),
            [("a", 0), ("b", 1), ("keep", 2), ("new", 1)]
        );
        assert!(files.marked.contains(Path::new("a/b/keep")));
        assert_eq!(files.selected.as_deref(), Some(Path::new("a/b/keep")));
        fs::remove_file(root.join("a/b/keep")).unwrap();
        changes.add(Path::new("a/b/keep"));
        let result = refresh_tree(root, files.tree.clone(), &changes, None);
        assert!(files.accept_tree(result));
        assert!(files.marked.is_empty() && files.selected.is_none());
    }

    #[test]
    fn revealing_new_item_keeps_other_expanded_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        for dir in ["old", "new"] {
            fs::create_dir(root.join(dir)).unwrap();
            fs::write(root.join(dir).join("entry"), "1").unwrap();
        }
        let old = reveal(root, Path::new("old/entry"), vec![]).unwrap();
        let expanded = old.entries.into_iter().filter(|e| e.expanded).collect();
        let next = reveal(root, Path::new("new/entry"), expanded).unwrap();
        assert_eq!(next.entries.iter().filter(|e| e.expanded).count(), 2);
        assert_eq!(next.entries.iter().filter(|e| e.name == "entry").count(), 2);
    }

    #[test]
    fn large_bursts_collapse_to_one_full_refresh() {
        let mut changes = Changes::default();
        for i in 0..500 {
            changes.add(Path::new(&format!("src/{i}")));
        }
        assert!(changes.paths.is_empty() && changes.full);
        assert!(changes.affects(Path::new("other/file")));
    }
}
