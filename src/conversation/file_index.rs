//! 工作区文件索引：在后台线程一次扫描项目文件与目录，为对话正文里的路径提供零阻塞解析与同名消歧。
use super::markdown::is_windows_drive_path;
use crate::files::{allowed_name, ignore::Rules};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Weak,
};

const MAX_FILES: usize = 100_000;
const MAX_DEPTH: usize = 40;
const MAX_BUCKET: usize = 16;
const MAX_CANDIDATE_BYTES: usize = 260;

const KNOWN_EXTENSIONLESS_FILES: &[&str] = &[
    "Makefile",
    "Dockerfile",
    "LICENSE",
    "CHANGELOG",
    "README",
    "Justfile",
    "Procfile",
    "Vagrantfile",
    "Gemfile",
    "Rakefile",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct IndexedEntry {
    pub rel: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug)]
enum NameBucket {
    Unique(IndexedEntry),
    Several(Vec<IndexedEntry>),
    Overflow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ResolvedFileRef {
    pub rel: String,
    pub abs: PathBuf,
    pub is_dir: bool,
    pub icon_name: String,
    pub line: Option<usize>,
}

/// 某次扫描得到的工作区内存索引。仅在后台线程构建，UI 渲染期只读查表。
#[derive(Clone, Debug)]
pub(super) struct FileIndex {
    root: PathBuf,
    root_norm: String,
    exact: HashMap<String, IndexedEntry>,
    by_name: HashMap<String, NameBucket>,
}

fn normalize_root(root: &Path) -> String {
    let raw = root.to_string_lossy().replace('\\', "/");
    let stripped = raw.strip_prefix("//?/").unwrap_or(&raw);
    let trimmed = stripped.trim_end_matches('/');
    if trimmed.is_empty() && raw.starts_with('/') {
        "/".to_owned()
    } else {
        trimmed.to_ascii_lowercase()
    }
}

impl FileIndex {
    fn new(root: PathBuf) -> Self {
        let root_norm = normalize_root(&root);
        Self {
            root,
            root_norm,
            exact: HashMap::new(),
            by_name: HashMap::new(),
        }
    }

    fn insert(&mut self, rel: &str, is_dir: bool) {
        let mut norm = rel.replace('\\', "/");
        while let Some(rest) = norm.strip_prefix("./") {
            norm = rest.to_owned();
        }
        let norm = norm.trim_matches('/').to_owned();
        if norm.is_empty() {
            return;
        }
        let key = norm.to_ascii_lowercase();
        if self.exact.contains_key(&key) {
            return;
        }
        let entry = IndexedEntry {
            rel: norm.clone(),
            is_dir,
        };
        self.exact.insert(key, entry.clone());
        let leaf = norm.rsplit('/').next().unwrap_or(&norm).to_ascii_lowercase();
        match self.by_name.get_mut(&leaf) {
            None => {
                self.by_name.insert(leaf, NameBucket::Unique(entry));
            }
            Some(bucket) => {
                let next = match std::mem::replace(bucket, NameBucket::Overflow) {
                    NameBucket::Unique(first) => NameBucket::Several(vec![first, entry]),
                    NameBucket::Several(mut list) if list.len() < MAX_BUCKET => {
                        list.push(entry);
                        NameBucket::Several(list)
                    }
                    _ => NameBucket::Overflow,
                };
                *bucket = next;
            }
        }
    }

    #[cfg(test)]
    pub(super) fn from_entries(root: PathBuf, entries: &[(&str, bool)]) -> Self {
        let mut idx = Self::new(root);
        for &(rel, is_dir) in entries {
            idx.insert(rel, is_dir);
        }
        idx
    }

    fn to_resolved(&self, entry: &IndexedEntry, line: Option<usize>) -> ResolvedFileRef {
        let abs = entry
            .rel
            .split('/')
            .fold(self.root.clone(), |acc, seg| acc.join(seg));
        let icon_name = entry
            .rel
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&entry.rel)
            .to_owned();
        ResolvedFileRef {
            rel: entry.rel.clone(),
            abs,
            is_dir: entry.is_dir,
            icon_name,
            line: (!entry.is_dir).then_some(line).flatten(),
        }
    }

    /// 校验候选片段是否真实存在于工作区索引中。
    /// `allow_bare_filename`: 仅对行内代码开启；纯文本里的孤立单词不按文件名匹配。
    pub(super) fn resolve(
        &self,
        candidate: &str,
        allow_bare_filename: bool,
    ) -> Option<ResolvedFileRef> {
        let trimmed = candidate.trim();
        if trimmed.is_empty()
            || trimmed.len() > MAX_CANDIDATE_BYTES
            || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
            || trimmed.contains("://")
            || trimmed.starts_with("\\\\")
            || trimmed.starts_with("//")
            || trimmed.starts_with('-')
            || trimmed.contains(['*', '?', '|', '<', '>', '"'])
        {
            return None;
        }

        let (raw_path, line) = split_candidate_line(trimmed)?;
        let mut norm = raw_path.replace('\\', "/");
        if let Some(rest) = norm.strip_prefix("//?/") {
            norm = rest.to_owned();
        }
        let had_trailing_slash = norm.ends_with('/');
        while let Some(rest) = norm.strip_prefix("./") {
            norm = rest.to_owned();
        }
        let norm = norm.trim_end_matches('/');
        if norm.is_empty() {
            return None;
        }

        let is_abs = is_windows_drive_path(norm) || norm.starts_with('/');
        let rel_lower = if is_abs {
            if self.root_norm.is_empty() {
                return None;
            }
            let lower = norm.to_ascii_lowercase();
            let stripped = if self.root_norm == "/" {
                lower.strip_prefix('/')?
            } else {
                let prefix = format!("{}/", self.root_norm);
                lower.strip_prefix(&prefix)?
            };
            stripped.to_owned()
        } else {
            norm.to_ascii_lowercase()
        };

        if rel_lower.is_empty()
            || rel_lower
                .split('/')
                .any(|seg| seg.is_empty() || seg == ".." || seg == ".")
        {
            return None;
        }

        if rel_lower.contains('/') {
            if let Some(entry) = self.exact.get(&rel_lower) {
                return Some(self.to_resolved(entry, line));
            }
            let leaf = rel_lower.rsplit('/').next()?;
            let suffix = format!("/{rel_lower}");
            let matched = match self.by_name.get(leaf)? {
                NameBucket::Unique(e) => e
                    .rel
                    .to_ascii_lowercase()
                    .ends_with(&suffix)
                    .then_some(e),
                NameBucket::Several(list) => {
                    let mut hits = list
                        .iter()
                        .filter(|e| e.rel.to_ascii_lowercase().ends_with(&suffix));
                    let first = hits.next()?;
                    hits.next().is_none().then_some(first)
                }
                NameBucket::Overflow => None,
            };
            return matched.map(|entry| self.to_resolved(entry, line));
        }

        if !allow_bare_filename {
            return None;
        }
        if had_trailing_slash {
            if let Some(entry) = self.exact.get(&rel_lower).filter(|e| e.is_dir) {
                return Some(self.to_resolved(entry, None));
            }
            if let Some(NameBucket::Unique(entry)) = self.by_name.get(&rel_lower)
                && entry.is_dir
            {
                return Some(self.to_resolved(entry, None));
            }
            return None;
        }

        let plausible = has_plausible_filename_dot(&rel_lower)
            || KNOWN_EXTENSIONLESS_FILES
                .iter()
                .any(|known| known.eq_ignore_ascii_case(&rel_lower));
        if !plausible {
            return None;
        }
        // 根目录存在同名文件（如 Cargo.toml）时优先命中根文件，不被子例包稀释成歧义。
        if let Some(entry) = self.exact.get(&rel_lower).filter(|e| !e.is_dir) {
            return Some(self.to_resolved(entry, line));
        }
        let Some(NameBucket::Unique(entry)) = self.by_name.get(&rel_lower) else {
            return None;
        };
        if entry.is_dir {
            return None;
        }
        Some(self.to_resolved(entry, line))
    }
}

fn has_plausible_filename_dot(lower_name: &str) -> bool {
    if let Some(rest) = lower_name.strip_prefix('.') {
        return !rest.is_empty()
            && !rest.starts_with('.')
            && !rest.ends_with('.')
            && rest.chars().any(char::is_alphanumeric);
    }
    let Some((stem, ext)) = lower_name.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && !ext.is_empty()
        && ext.len() <= 16
        && ext.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        && ext.chars().any(|c| c.is_ascii_alphabetic())
}

fn parse_pos_digits(s: &str) -> Option<(usize, &str)> {
    let end = s
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(s.len());
    if end == 0 {
        return None;
    }
    let line = s[..end].parse::<usize>().ok().filter(|&n| n > 0)?;
    Some((line, &s[end..]))
}

fn split_candidate_line(s: &str) -> Option<(&str, Option<usize>)> {
    if let Some((path, frag)) = s.split_once('#') {
        let rest = frag.strip_prefix(['L', 'l'])?;
        let (line, tail) = parse_pos_digits(rest)?;
        if !tail.is_empty() {
            let after_dash = tail.strip_prefix('-')?;
            let after_l = after_dash.strip_prefix(['L', 'l']).unwrap_or(after_dash);
            let (_, end_tail) = parse_pos_digits(after_l)?;
            if !end_tail.is_empty() {
                return None;
            }
        }
        return Some((path, Some(line)));
    }
    if s.ends_with(')')
        && let Some(open) = s.rfind('(')
    {
        let inner = &s[open + 1..s.len() - 1];
        if !inner.is_empty()
            && inner.chars().all(|c| c.is_ascii_digit() || c == ',')
            && let Some((line, _)) = parse_pos_digits(inner)
        {
            return Some((&s[..open], Some(line)));
        }
    }
    let skip = if is_windows_drive_path(s) { 2 } else { 0 };
    let Some(colon) = s[skip..].find(':').map(|i| i + skip) else {
        return Some((s, None));
    };
    let rest = &s[colon + 1..];
    let Some((line, tail)) = parse_pos_digits(rest) else {
        return None;
    };
    if !tail.is_empty()
        && (!tail
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ':' | '-'))
            || tail.ends_with([':', '-']))
    {
        return None;
    }
    Some((&s[..colon], Some(line)))
}

fn ends_with_path_suffix(full: &str, suffix: &str) -> bool {
    let f = full.to_ascii_lowercase();
    let s = suffix.to_ascii_lowercase();
    f == s || f.ends_with(&format!("/{s}"))
}

/// 在单条回复内将真实文件路径缩成短文件名；目录保留路径；同名文件自动补最少上级目录消歧。
pub(super) fn short_display_label(
    rel: &str,
    is_dir: bool,
    line: Option<usize>,
    basename_paths: &HashMap<String, Vec<String>>,
) -> String {
    let base = if is_dir {
        rel.to_owned()
    } else {
        let leaf = rel.rsplit('/').next().unwrap_or(rel);
        let key = leaf.to_ascii_lowercase();
        let conflict = basename_paths
            .get(&key)
            .is_some_and(|paths| paths.len() > 1);
        if !conflict {
            leaf.to_owned()
        } else {
            let paths = &basename_paths[&key];
            let segs: Vec<&str> = rel.split('/').collect();
            let mut chosen = None;
            for take in 2..=segs.len() {
                let candidate = segs[segs.len() - take..].join("/");
                let hits = paths
                    .iter()
                    .filter(|p| ends_with_path_suffix(p, &candidate))
                    .count();
                if hits <= 1 {
                    chosen = Some(candidate);
                    break;
                }
            }
            chosen.unwrap_or_else(|| rel.to_owned())
        }
    };
    match line {
        Some(n) => format!("{base}:{n}"),
        None => base,
    }
}

/// 在后台线程扫描 `root`，遵守 `.gitignore` 与工作区安全忽略规则。
pub(super) fn scan(root: PathBuf, life: Weak<()>) -> FileIndex {
    let mut index = FileIndex::new(root.clone());
    let rules = Rules::load(&root);
    let top = root.clone();
    let entries = ::ignore::WalkBuilder::new(&root)
        .standard_filters(false)
        .git_ignore(true)
        .git_exclude(true)
        .require_git(false)
        .max_depth(Some(MAX_DEPTH))
        .filter_entry(move |entry| {
            let Ok(path) = entry.path().strip_prefix(&top) else {
                return false;
            };
            let folder = entry.file_type().is_some_and(|kind| kind.is_dir());
            path.as_os_str().is_empty()
                || (allowed_name(entry.file_name()) && !rules.contains(path, folder))
        })
        .build();

    let mut count = 0usize;
    for entry in entries.flatten() {
        if life.strong_count() == 0 || count >= MAX_FILES {
            break;
        }
        let Ok(rel_path) = entry.path().strip_prefix(&root) else {
            continue;
        };
        let Some(rel) = rel_path.to_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if rel.contains('"') || rel.chars().any(char::is_control) {
            continue;
        }
        let is_dir = entry
            .file_type()
            .is_some_and(|k| k.is_dir() || (k.is_symlink() && entry.path().is_dir()));
        index.insert(rel, is_dir);
        count += 1;
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_index() -> FileIndex {
        FileIndex::from_entries(
            PathBuf::from(r"F:\work\CLI-Manager"),
            &[
                ("Cargo.toml", false),
                (".gitignore", false),
                ("Makefile", false),
                ("src", true),
                ("src/ui.rs", false),
                ("src/conversation", true),
                ("src/conversation/markdown.rs", false),
                ("src/conversation/mod.rs", false),
                ("src/files/mod.rs", false),
                ("src/files/markdown_blocks.rs", false),
                ("src-tauri/resources", true),
                ("apps/web/dist", true),
                ("apps/web/v1.0", true),
            ],
        )
    }

    #[test]
    fn resolves_exact_suffix_unique_bare_and_rejects_ambiguous_or_noise() {
        let idx = sample_index();

        // 相对路径 + 行号
        let r = idx
            .resolve("src/conversation/markdown.rs:935", true)
            .expect("exact relative path");
        assert_eq!(r.rel, "src/conversation/markdown.rs");
        assert_eq!(r.line, Some(935));
        assert!(!r.is_dir);

        // 目录识别
        let dir1 = idx.resolve("src-tauri/resources", true).expect("dir ref");
        assert!(dir1.is_dir);
        assert_eq!(dir1.rel, "src-tauri/resources");
        assert_eq!(dir1.icon_name, "resources");

        let dir2 = idx.resolve("apps/web/dist/", false).expect("trailing slash dir");
        assert!(dir2.is_dir);
        assert_eq!(dir2.rel, "apps/web/dist");

        // 部分后缀路径（无完整根前缀）
        let suf = idx
            .resolve("conversation/markdown.rs#L10-L20", true)
            .expect("unique suffix");
        assert_eq!(suf.rel, "src/conversation/markdown.rs");
        assert_eq!(suf.line, Some(10));

        // 唯一裸文件名
        assert_eq!(
            idx.resolve("markdown.rs", true).unwrap().rel,
            "src/conversation/markdown.rs"
        );
        assert_eq!(idx.resolve("Cargo.toml", true).unwrap().rel, "Cargo.toml");
        assert_eq!(idx.resolve(".gitignore", true).unwrap().rel, ".gitignore");
        assert_eq!(idx.resolve("Makefile", true).unwrap().rel, "Makefile");

        // 同名文件禁止在无路径时自动消歧
        assert!(idx.resolve("mod.rs", true).is_none());
        assert_eq!(
            idx.resolve("conversation/mod.rs", true).unwrap().rel,
            "src/conversation/mod.rs"
        );

        // 纯文本中禁止裸文件名；带斜杠的路径允许
        assert!(idx.resolve("markdown.rs", false).is_none());
        assert!(idx.resolve("src/ui.rs(42,5)", false).is_some());

        // 噪音拦截：版本号 / 非法后缀 / 目录单词 / 命令行标志
        assert!(idx.resolve("v1.5.1", true).is_none());
        assert!(idx.resolve("Node.js", true).is_none());
        assert!(idx.resolve("master", true).is_none());
        assert!(idx.resolve("src", true).is_none());
        assert_eq!(idx.resolve("src/", true).unwrap().rel, "src");
        assert!(idx.resolve("v1.0", true).is_none());
        assert!(idx.resolve("cargo test", true).is_none());
        assert!(idx.resolve("-p", true).is_none());

        // Windows 绝对路径（位于项目内 vs 项目外）
        let abs_in = idx
            .resolve(r"F:\work\CLI-Manager\src\ui.rs:12:4", false)
            .expect("inside root");
        assert_eq!(abs_in.rel, "src/ui.rs");
        assert_eq!(abs_in.line, Some(12));
        assert!(idx.resolve(r"C:\Windows\System32\cmd.exe", true).is_none());
        assert!(idx.resolve(r"\\server\share\a.rs", true).is_none());
    }

    #[test]
    fn disambiguates_short_labels_only_when_basenames_collide() {
        let mut map = HashMap::new();
        map.insert(
            "markdown.rs".to_owned(),
            vec![
                "src/conversation/markdown.rs".to_owned(),
                "src/files/markdown.rs".to_owned(),
            ],
        );
        map.insert("ui.rs".to_owned(), vec!["src/ui.rs".to_owned()]);
        map.insert(
            "cargo.toml".to_owned(),
            vec!["Cargo.toml".to_owned(), "apps/web/Cargo.toml".to_owned()],
        );

        assert_eq!(
            short_display_label("src/ui.rs", false, Some(42), &map),
            "ui.rs:42"
        );
        assert_eq!(
            short_display_label("src/conversation/markdown.rs", false, Some(10), &map),
            "conversation/markdown.rs:10"
        );
        assert_eq!(
            short_display_label("src/files/markdown.rs", false, None, &map),
            "files/markdown.rs"
        );
        assert_eq!(
            short_display_label("src-tauri/resources", true, None, &map),
            "src-tauri/resources"
        );
        assert_eq!(
            short_display_label("Cargo.toml", false, None, &map),
            "Cargo.toml"
        );
        assert_eq!(
            short_display_label("apps/web/Cargo.toml", false, None, &map),
            "web/Cargo.toml"
        );
    }

    #[test]
    fn scans_real_repo_manifest_dir_and_resolves_all_prompt_paths() {
        let life = std::sync::Arc::new(());
        let idx = scan(PathBuf::from(env!("CARGO_MANIFEST_DIR")), std::sync::Arc::downgrade(&life));

        let md = idx
            .resolve("src/conversation/markdown.rs:42", true)
            .expect("src/conversation/markdown.rs:42");
        assert_eq!(md.rel, "src/conversation/markdown.rs");
        assert_eq!(md.line, Some(42));
        assert!(!md.is_dir);

        let files_md = idx
            .resolve("src/files/markdown.rs", true)
            .expect("src/files/markdown.rs");
        assert_eq!(files_md.rel, "src/files/markdown.rs");

        // 根 Cargo.toml 即使 examples/ 中也有同名文件仍可解析到根路径
        let root_cargo = idx.resolve("Cargo.toml", true).expect("Cargo.toml");
        assert_eq!(root_cargo.rel, "Cargo.toml");

        let mermaid = idx.resolve("mermaid.rs", true).expect("mermaid.rs");
        assert_eq!(mermaid.rel, "src/conversation/mermaid.rs");

        let dir = idx.resolve("src/conversation", true).expect("src/conversation");
        assert_eq!(dir.rel, "src/conversation");
        assert!(dir.is_dir);

        let plain = idx.resolve("src/ui.rs:968", false).expect("src/ui.rs:968");
        assert_eq!(plain.rel, "src/ui.rs");
        assert_eq!(plain.line, Some(968));

        assert!(idx.resolve("v1.5.14", true).is_none());
        assert!(idx.resolve("cargo test --locked", true).is_none());
    }
}
