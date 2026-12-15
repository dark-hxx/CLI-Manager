//! GitHub 公共仓库只读操作。先解析提交，再用该提交的目录树和 Git blob ID 校验原始字节。
use super::{Language, deploy, local};
use crate::extensions::records::{front_matter, metadata};
use percent_encoding::percent_decode_str;
use serde::Deserialize;
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use url::Url;

const MAX_TREE: usize = 16 * 1024 * 1024;
const MAX_PACKAGES: usize = 128;
const MAX_BATCH_BYTES: usize = 16 * 1024 * 1024;
const MAX_BATCH_FILES: usize = 256;

#[derive(Debug, Clone)]
pub(super) struct Repository {
    pub owner: String,
    pub name: String,
    pub reference: String,
    pub directory: String,
}

fn component(s: &str) -> bool {
    s.len() <= 128
        && !s.starts_with('.')
        && deploy::allowed(s)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn valid_part(s: &str) -> bool {
    deploy::allowed(s)
        && s.len() <= 200
        && !s.contains(['%', '#'])
        && !s
            .chars()
            .any(|c| matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

impl Repository {
    pub fn parse(fields: [&str; 3]) -> Option<Self> {
        let [link, branch, folder] = fields.map(str::trim);
        let raw = link
            .strip_prefix("https://github.com/")
            .unwrap_or(link)
            .trim_end_matches('/');
        if raw.len() > 2048 || raw.contains(['?', '#', '\\']) {
            return None;
        }
        let mut parts = raw.split('/');
        let owner = parts.next()?;
        let repo = parts.next()?;
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        if !component(owner) || !component(repo) {
            return None;
        }
        let mut reference = branch.to_owned();
        if folder.starts_with('/') {
            return None;
        }
        let mut directory = folder.trim_end_matches('/').to_owned();
        if let Some(kind) = parts.next() {
            if !matches!(kind, "tree" | "blob") {
                return None;
            }
            let tail = parts
                .map(|s| {
                    let segment = percent_decode_str(s).decode_utf8().ok()?;
                    valid_part(&segment).then(|| segment.into_owned())
                })
                .collect::<Option<Vec<_>>>()?;
            if reference.is_empty() {
                reference = tail.first()?.clone();
            }
            let path = tail.join("/");
            let rest = if path == reference {
                ""
            } else {
                path.strip_prefix(&format!("{reference}/"))?
            };
            let embedded = if kind == "blob" {
                if rest == "SKILL.md" {
                    ""
                } else {
                    rest.strip_suffix("/SKILL.md")?
                }
            } else {
                rest
            };
            if directory.is_empty() {
                directory = embedded.into();
            } else if !embedded.is_empty() && directory != embedded {
                return None;
            }
        }
        if reference.is_empty() {
            reference = "HEAD".into();
        }
        if reference.len() > 256
            || !reference.split('/').all(valid_part)
            || directory.len() > 1024
            || (!directory.is_empty() && !directory.split('/').all(valid_part))
        {
            return None;
        }
        Some(Self {
            owner: owner.into(),
            name: repo.into(),
            reference,
            directory,
        })
    }

    pub fn label(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    pub fn discover(
        self,
        lang: Language,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Preview, String> {
        let invalid = lang.t(
            "GitHub 目录响应无效或已截断",
            "Invalid or truncated GitHub response",
        );
        let mut url = Url::parse(&format!(
            "https://api.github.com/repos/{}/commits",
            self.label()
        ))
        .map_err(|_| invalid)?;
        url.path_segments_mut()
            .map_err(|_| invalid)?
            .push(&self.reference);
        #[derive(Deserialize)]
        struct Commit {
            sha: String,
        }
        let bytes = fetch(url.as_str(), MAX_TREE, lang, current)?;
        let commit = serde_json::from_slice::<Commit>(&bytes)
            .map_err(|_| invalid)?
            .sha;
        if !oid(&commit) {
            return Err(invalid.into());
        }
        let url = format!(
            "https://api.github.com/repos/{}/git/trees/{commit}?recursive=1",
            self.label()
        );
        let data = fetch(&url, MAX_TREE, lang, current)?;
        let tree: Tree = serde_json::from_slice(&data).map_err(|_| invalid)?;
        if tree.truncated {
            return Err(invalid.into());
        }
        let mut preview = self.candidates(commit, tree.tree, lang)?;
        preview.read_manifests(lang, current)?;
        Ok(preview)
    }

    fn candidates(
        self,
        commit: String,
        entries: Vec<Entry>,
        lang: Language,
    ) -> Result<Preview, String> {
        let paths = entries
            .iter()
            .filter(|e| e.path == "SKILL.md" || e.path.ends_with("/SKILL.md"))
            .filter(|e| e.file())
            .filter_map(|e| {
                e.path.rsplit_once('/').map_or(Some(""), |(folder, _)| {
                    folder.split('/').all(valid_part).then_some(folder)
                })
            })
            .filter(|path| {
                self.directory.is_empty()
                    || *path == self.directory
                    || path
                        .strip_prefix(&self.directory)
                        .is_some_and(|s| s.starts_with('/'))
            })
            .collect::<BTreeSet<_>>();
        if paths.is_empty() {
            return Err(lang
                .t("此范围没有找到 SKILL.md", "No SKILL.md in this scope")
                .into());
        }
        if paths.len() > MAX_PACKAGES {
            return Err(lang
                .t(
                    "候选超过 128 个，请指定子目录",
                    "More than 128 candidates. Narrow the subdirectory.",
                )
                .into());
        }
        let mut packages = Vec::new();
        for folder in &paths {
            let name = if folder.is_empty() {
                self.name.as_str()
            } else {
                folder.rsplit('/').next().unwrap_or("")
            };
            let mut pkg = Package {
                folder: folder.to_string(),
                name: name.into(),
                description: String::new(),
                version: String::new(),
                manifest: String::new(),
                files: Vec::new(),
                skipped: 0,
                bytes: 0,
                blocked: name.starts_with('.') || folder.len() > 1024,
            };
            let mut types = BTreeMap::<String, (String, bool)>::new();
            let prefix = format!("{folder}/");
            for entry in &entries {
                let rel = if folder.is_empty() {
                    entry.path.as_str()
                } else if let Some(path) = entry.path.strip_prefix(&prefix) {
                    path
                } else {
                    continue;
                };
                if entry.kind == "tree" && entry.mode == "040000" {
                    continue;
                }
                let parts = rel.split('/').collect::<Vec<_>>();
                if !parts.iter().all(|s| valid_part(s)) {
                    pkg.blocked = true;
                    break;
                }
                if parts.iter().any(|v| v.starts_with('.'))
                    || rel.match_indices('/').any(|(i, _)| {
                        let nested = &entry.path[..entry.path.len() - rel.len() + i];
                        paths.contains(nested)
                    })
                {
                    pkg.skipped += 1;
                    continue;
                }
                if parts.len() > deploy::MAX_DEPTH
                    || !entry.file()
                    || !oid(&entry.sha)
                    || entry.size.is_none()
                {
                    pkg.blocked = true;
                    break;
                }
                // 包内大小写冲突或父文件同名时整包拒绝，不做隐式重命名。
                for i in 1..=parts.len() {
                    let key = parts[..i].join("/");
                    let value = (key.clone(), i == parts.len());
                    if let Some(old) = types.insert(key.to_lowercase(), value.clone())
                        && (old != value || value.1)
                    {
                        pkg.blocked = true;
                    }
                }
                let size = entry.size.unwrap_or_default();
                pkg.bytes = pkg.bytes.saturating_add(size);
                if types.len() > deploy::MAX_ENTRIES
                    || pkg.bytes > deploy::MAX_SKILL
                    || (rel == "SKILL.md" && (size == 0 || size > local::MAX_BYTES))
                {
                    pkg.blocked = true;
                    break;
                }
                pkg.files.push(FileSpec {
                    relative: rel.into(),
                    sha: entry.sha.clone(),
                    size,
                });
            }
            packages.push(pkg);
        }
        Ok(Preview {
            repo: self,
            commit,
            packages,
        })
    }
}

fn fetch(
    url: &str,
    limit: usize,
    lang: Language,
    current: &dyn Fn() -> bool,
) -> Result<Vec<u8>, String> {
    crate::online::get(url, limit, current).map_err(|message| {
        let hint = if message.contains("404") {
            lang.t(
                "未找到公开仓库、分支或文件",
                "Public repository, ref or file not found",
            )
        } else if message.contains("403") || message.contains("429") {
            lang.t(
                "GitHub 拒绝请求或达到限额，请稍后再试",
                "GitHub denied or rate-limited this request. Retry later.",
            )
        } else {
            lang.t(
                "GitHub 下载失败，请检查网络或稍后重试",
                "GitHub request failed. Check your connection and retry.",
            )
        };
        format!("{hint} · {message}")
    })
}

#[derive(Deserialize)]
struct Tree {
    truncated: bool,
    tree: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    path: String,
    mode: String,
    sha: String,
    size: Option<usize>,
    #[serde(rename = "type")]
    kind: String,
}
impl Entry {
    fn file(&self) -> bool {
        self.kind == "blob" && matches!(self.mode.as_str(), "100644" | "100755")
    }
}

fn oid(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

#[derive(Debug)]
struct FileSpec {
    relative: String,
    sha: String,
    size: usize,
}

impl FileSpec {
    fn download(
        &self,
        base: &Url,
        folder: &str,
        lang: Language,
        current: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        let mut url = base.clone();
        let bad = lang.t(
            "文件与 GitHub 目录不一致，请重新扫描",
            "Content differs from GitHub preview. Scan again.",
        );
        url.path_segments_mut()
            .map_err(|_| bad)?
            .extend(folder.split('/').filter(|s| !s.is_empty()))
            .extend(self.relative.split('/'));
        let data = fetch(url.as_str(), self.size, lang, current)?;
        if !self.verify(&data) {
            return Err(bad.to_string());
        }
        Ok(data)
    }

    fn verify(&self, bytes: &[u8]) -> bool {
        if bytes.len() != self.size {
            return false;
        }
        let mut hash = Sha1::new();
        hash.update(format!("blob {}\0", bytes.len()));
        hash.update(bytes);
        let mut hex = String::with_capacity(40);
        for b in hash.finalize() {
            use std::fmt::Write;
            let _ = write!(hex, "{b:02x}");
        }
        hex.eq_ignore_ascii_case(&self.sha)
    }
}

#[derive(Debug)]
pub(super) struct Package {
    pub folder: String,
    pub name: String,
    pub description: String,
    pub version: String,
    manifest: String,
    pub bytes: usize,
    pub blocked: bool,
    pub skipped: usize,
    files: Vec<FileSpec>,
}
impl Package {
    pub fn count(&self) -> usize {
        self.files.len()
    }

    // 只识别顶层单行元数据；不解释 YAML 标签、模板或任何可执行内容。
    fn set_manifest(&mut self, data: Vec<u8>) {
        let Ok(text) = String::from_utf8(data) else {
            self.blocked = true;
            return;
        };
        if text.trim().is_empty() || text.contains('\0') {
            self.blocked = true;
            return;
        }
        self.manifest = text;
        (self.version, self.description) = metadata(&self.manifest);
        for (key, value) in front_matter(&self.manifest) {
            if key != "name" || value.is_empty() {
                continue;
            }
            if valid_part(value) && !value.starts_with('.') && value.len() <= 128 {
                self.name = value.into();
            } else {
                self.blocked = true;
            }
        }
    }
}

#[derive(Debug)]
pub(super) struct Preview {
    pub repo: Repository,
    pub commit: String,
    pub packages: Vec<Package>,
}

pub(super) struct Bundle {
    pub name: String,
    pub directory: String,
    pub files: deploy::Tree,
    pub manifest: String,
}

impl Preview {
    fn base(&self) -> Url {
        Url::parse(&format!(
            "https://raw.githubusercontent.com/{}/{}",
            self.repo.label(),
            self.commit
        ))
        .expect("validated GitHub components and commit")
    }

    fn read_manifests(
        &mut self,
        lang: Language,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<(), String> {
        let base = &self.base();
        for group in self.packages.chunks_mut(4) {
            if !current() {
                return Err("Cancelled".into());
            }
            std::thread::scope(|scope| -> Result<(), String> {
                let mut jobs = Vec::new();
                for pkg in group.iter_mut().filter(|p| !p.blocked) {
                    jobs.push(scope.spawn(move || {
                        let manifest = pkg
                            .files
                            .iter()
                            .find(|f| f.relative == "SKILL.md")
                            .ok_or_else(|| lang.t("找不到入口文件", "Missing SKILL.md"))?;
                        let contents = manifest.download(base, &pkg.folder, lang, current)?;
                        pkg.set_manifest(contents);
                        Ok::<_, String>(())
                    }));
                }
                for job in jobs {
                    job.join()
                        .map_err(|_| lang.t("读取失败", "Read failed"))??;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub fn selection(
        &self,
        selected: &BTreeSet<usize>,
        lang: Language,
    ) -> Result<Vec<&Package>, String> {
        let mut names = BTreeSet::new();
        let mut bytes = 0;
        let mut files = 0;
        let mut items = Vec::new();
        for &n in selected {
            let package = self.packages.get(n).filter(|p| !p.blocked).ok_or_else(|| {
                lang.t(
                    "此 Skill 包含不安全路径或超出限制",
                    "Package is unsafe or exceeds the limit",
                )
            })?;
            if !names.insert(package.name.to_lowercase()) {
                return Err(lang
                    .t(
                        "所选 Skill 目录同名，请分开选择",
                        "Duplicate skill directory names in this selection",
                    )
                    .into());
            }
            bytes += package.bytes;
            files += package.count();
            items.push(package);
        }
        if items.is_empty() {
            return Err(lang.t("请先勾选 Skill", "Select at least one skill").into());
        }
        if bytes > MAX_BATCH_BYTES || files > MAX_BATCH_FILES {
            return Err(lang
                .t(
                    "单批最多 256 个文件、16 MiB，请分批安装",
                    "Batch limit: 256 files, 16 MiB. Reduce your selection.",
                )
                .into());
        }
        Ok(items)
    }

    pub fn download(
        &self,
        selected: &BTreeSet<usize>,
        lang: Language,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Vec<Bundle>, String> {
        let mut bundles = Vec::new();
        for package in self.selection(selected, lang)? {
            let mut tree = deploy::Tree::new();
            let bad = lang.t(
                "内容与 GitHub 预览不一致，请重新扫描",
                "Content differs from GitHub preview. Scan again.",
            );
            let base = &self.base();
            tree.insert(
                PathBuf::from("SKILL.md"),
                Some(package.manifest.as_bytes().to_vec()),
            );
            for chunk in package.files.chunks(4) {
                if !current() {
                    return Err("Cancelled".into());
                }
                std::thread::scope(|scope| -> Result<(), String> {
                    let mut jobs = Vec::new();
                    for file in chunk.iter().filter(|f| f.relative != "SKILL.md") {
                        jobs.push(scope.spawn(move || {
                            let data = file.download(base, &package.folder, lang, current)?;
                            Ok::<_, String>((PathBuf::from(&file.relative), data))
                        }));
                    }
                    for job in jobs {
                        let (path, data) = job.join().map_err(|_| bad)??;
                        for parent in path
                            .ancestors()
                            .skip(1)
                            .filter(|p| !p.as_os_str().is_empty())
                        {
                            tree.entry(parent.to_owned()).or_insert(None);
                        }
                        tree.insert(path, Some(data));
                    }
                    Ok(())
                })?;
            }
            bundles.push(Bundle {
                name: package.name.clone(),
                directory: package.folder.clone(),
                files: tree,
                manifest: package.manifest.clone(),
            });
        }
        Ok(bundles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn entry(path: &str) -> Entry {
        Entry {
            path: path.into(),
            mode: "100644".into(),
            kind: "blob".into(),
            size: Some(8),
            sha: "a".repeat(40),
        }
    }

    #[test]
    fn verify_length_and_git_blob_not_just_the_path() {
        let blob = FileSpec {
            relative: "SKILL.md".into(),
            size: 6,
            sha: "ce013625030ba8dba906f756967f9e9ca394464a".into(),
        };
        assert!(blob.verify(b"hello\n"));
        assert!(!blob.verify(b"hello"));
        assert!(!blob.verify(b"hellO\n"));
    }

    #[test]
    fn scoped_discovery_and_manifest_name_do_not_mix_neighboring_packages() {
        let entries = [
            "samples/SKILL.md",
            "samples/.gitignore",
            "samples/code/main.py",
            "samples/nested/SKILL.md",
            "samples/nested/src.txt",
            "samples2/SKILL.md",
        ]
        .map(entry);
        let lang = Language::English;
        let mut preview = Repository::parse(["org/r", "", "samples"])
            .unwrap()
            .candidates("0".repeat(40), entries.into(), lang)
            .unwrap();
        assert_eq!(preview.packages.len(), 2);
        let first = &mut preview.packages[0];
        assert_eq!(first.skipped, 3);
        assert_eq!(first.count(), 2);
        first.set_manifest(
            b"---\nname: Demo\nversion: '1.3'\ndescription: \"one: two\"\n---\nText".to_vec(),
        );
        assert_eq!(first.name, "Demo");
        assert_eq!(first.description, "one: two");
        assert_eq!(first.version, "1.3");
        preview.packages[1].set_manifest(b"---\nname: demo\n---".to_vec());
        assert!(preview.selection(&BTreeSet::from([0, 1]), lang).is_err());
        assert!(preview.selection(&BTreeSet::from([1]), lang).is_ok());
        preview.packages[0].set_manifest(b"---\nname: ../escape\n---".to_vec());
        assert!(preview.selection(&BTreeSet::from([0]), lang).is_err());
        preview.packages[1].set_manifest(vec![0xff]);
        assert!(preview.selection(&BTreeSet::from([1]), lang).is_err());
    }

    #[test]
    fn tree_safety_checks_block_the_entire_affected_package() {
        let lang = Language::English;
        for items in [
            vec![Entry {
                mode: "120000".into(),
                ..entry("link")
            }],
            vec![Entry {
                size: Some(deploy::MAX_SKILL),
                ..entry("big")
            }],
            vec![entry("../bad")],
            vec![entry("a/b/c/d/e/f/g")],
            vec![entry("foo"), entry("FOO/a")],
            vec![entry("skill.md")],
            vec![entry("x:ads")],
            vec![entry("aux.ini")],
        ] {
            let entries = std::iter::once(entry("SKILL.md")).chain(items).collect();
            let preview = Repository::parse(["org/r", "", ""])
                .unwrap()
                .candidates("0".repeat(40), entries, lang)
                .unwrap();
            assert!(preview.selection(&BTreeSet::from([0]), lang).is_err());
        }
    }
}
