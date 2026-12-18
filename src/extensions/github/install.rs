use super::{
    Language, Library, Tool, deploy, local,
    repository::{Bundle, Preview, Repository},
};
use crate::extensions::records::{Installation, Origin, metadata};
use deploy::Issue;
#[cfg(not(target_os = "macos"))]
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use {crate::platform::extensions as mac, std::fs::File};

/// 预览阶段只计算目录，不创建文件。额外的 CLI 投放和入库是两次独立的发布。
pub(super) struct Plan {
    root: PathBuf,
    github: Option<(Repository, String)>,
    pub library: PathBuf,
    pub target: Option<(Tool, PathBuf)>,
    pub bundles: Vec<Bundle>,
    #[cfg(target_os = "macos")]
    root_guard: Vec<File>,
    #[cfg(target_os = "macos")]
    target_guard: Vec<File>,
}

pub(super) struct Report {
    pub paths: Vec<PathBuf>,
    pub results: Vec<(String, bool)>,
    updates: Vec<(Option<Origin>, Option<Installation>)>,
}

impl Report {
    // A successful CLI retry against an existing library entry is a change too.
    pub fn save(&self, library: &mut Library) -> Result<bool, local::Issue> {
        if self.paths.is_empty() {
            return Ok(false);
        }
        let mut next = library.clone();
        next.add_skills(&self.paths)?;
        for (path, (origin, install)) in self.paths.iter().zip(&self.updates) {
            let reference = next
                .skills
                .iter()
                .find(|s| local::same_path(path, s))
                .ok_or(local::Issue::Invalid)?;
            next.records
                .update(reference, origin.clone(), install.clone());
        }
        if !next.valid() {
            return Err(local::Issue::Invalid);
        }
        if next.skills == library.skills && next.records == library.records {
            return Ok(false);
        }
        *library = next;
        Ok(true)
    }
}

impl Plan {
    pub fn new(
        root: &Path,
        preview: &Preview,
        bundles: Vec<Bundle>,
        target: Option<(Tool, PathBuf)>,
        library: &Library,
        lang: Language,
    ) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        let mut target_guard = Vec::new();
        if let Some((cli, home)) = &target {
            if !matches!(cli, Tool::Codex | Tool::Claude)
                || bundles
                    .iter()
                    .any(|s| !local::local_path(&home.join("skills").join(&s.name)))
            {
                return Err(lang
                    .t("CLI 目标路径无效", "Invalid CLI destination")
                    .to_owned());
            }
            let _guard = deploy::lock_root(home, false).map_err(|_| {
                lang.t(
                    "CLI Home 不可用，请检查目标目录，或选择仅入本地库",
                    "CLI Home unavailable. Check the destination or choose library only.",
                )
            })?;
            #[cfg(target_os = "macos")]
            {
                target_guard = _guard;
            }
        }
        let library_dir = root
            .join("skills")
            .join("github")
            .join(&preview.repo.owner)
            .join(&preview.repo.name)
            .join(&preview.commit);
        let paths = bundles
            .iter()
            .map(|p| library_dir.join(&p.name))
            .collect::<Vec<_>>();
        library.clone().add_skills(&paths).map_err(|_| {
            lang.t(
                "本地清单最多 128 项，或目标路径无效",
                "Invalid path or local library limit (128) reached",
            )
        })?;
        Ok(Self {
            root: root.to_owned(),
            #[cfg(target_os = "macos")]
            root_guard: deploy::lock_root(root, false).map_err(|e| failure(e, lang).to_owned())?,
            #[cfg(target_os = "macos")]
            target_guard,
            github: Some((preview.repo.clone(), preview.commit.clone())),
            library: library_dir,
            target,
            bundles,
        })
    }

    pub fn local(dir: &Path, cli: Tool, home: PathBuf) -> Result<Self, Issue> {
        let _held = deploy::lock_root(dir, false)?;
        let _target = deploy::lock_root(&home, false)?;
        let name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Issue::Unsafe)?;
        let dest = home.join("skills").join(name);
        if !matches!(cli, Tool::Codex | Tool::Claude)
            || name.starts_with('.')
            || !local::local_path(&dest)
            || dest.ancestors().any(|p| local::same_path(dir, p))
        {
            return Err(Issue::Unsafe);
        }
        let files = deploy::tree(dir)?;
        if files.keys().any(|p| {
            p.components().count() > 1
                && p.file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case("SKILL.md"))
        }) {
            return Err(Issue::Unsafe);
        }
        let bytes = files
            .get(Path::new("SKILL.md"))
            .and_then(Option::as_ref)
            .ok_or(Issue::Format)?;
        if bytes.len() > local::MAX_BYTES {
            return Err(Issue::Limit);
        }
        let manifest = std::str::from_utf8(bytes).map_err(|_| Issue::Format)?;
        if manifest.trim().is_empty() || manifest.contains('\0') {
            return Err(Issue::Format);
        }
        Ok(Self {
            root: dir.to_owned(),
            #[cfg(target_os = "macos")]
            root_guard: _held,
            #[cfg(target_os = "macos")]
            target_guard: _target,
            github: None,
            library: dir.parent().ok_or(Issue::Unsafe)?.to_owned(),
            target: Some((cli, home)),
            bundles: vec![Bundle {
                name: name.to_owned(),
                directory: String::new(),
                manifest: manifest.to_owned(),
                files,
            }],
        })
    }

    pub fn publish(&self, lang: Language) -> Report {
        let mut result = Report {
            paths: Vec::new(),
            results: Vec::new(),
            updates: Vec::new(),
        };
        for bundle in &self.bundles {
            let path = self.library.join(&bundle.name);
            let mut message = String::new();
            let origin = if let Some((repo, commit)) = &self.github {
                match publish_one(
                    &self.root,
                    &path,
                    bundle,
                    #[cfg(target_os = "macos")]
                    &self.root_guard,
                ) {
                    Ok(changed) => message.push_str(if changed {
                        lang.t("已入库", "Added")
                    } else {
                        lang.t("已在库中", "Already present")
                    }),
                    Err(issue) => {
                        result.results.push((
                            format!(
                                "{} · {} · {}",
                                bundle.name,
                                lang.t("入库失败", "Library failed"),
                                failure(issue, lang)
                            ),
                            false,
                        ));
                        continue;
                    }
                }
                let (version, description) = metadata(&bundle.manifest);
                Some(Origin {
                    repository: repo.label(),
                    reference: repo.reference.clone(),
                    directory: bundle.directory.clone(),
                    commit: commit.clone(),
                    version,
                    description,
                })
            } else {
                // A local reference can change after review. Publish only the reviewed bytes.
                let unchanged = deploy::lock_root(&self.root, false).is_ok_and(|_held| {
                    #[cfg(target_os = "macos")]
                    if deploy::verify_parents(&self.root_guard, &_held).is_err() {
                        return false;
                    }
                    deploy::tree(&self.root).is_ok_and(|current| current == bundle.files)
                });
                if !unchanged {
                    result.results.push((
                        lang.t(
                            "源文件已变化或不可读，未复制。请重新预览。",
                            "Source changed or unavailable. Nothing copied; review again.",
                        )
                        .into(),
                        false,
                    ));
                    continue;
                }
                None
            };
            let mut ok = true;
            let install = self.target.as_ref().map(|(cli, home)| {
                let dest = home.join("skills").join(&bundle.name);
                let outcome = publish_one(
                    home,
                    &dest,
                    bundle,
                    #[cfg(target_os = "macos")]
                    &self.target_guard,
                );
                ok = outcome.is_ok();
                if !message.is_empty() {
                    message.push_str(" · ");
                }
                message.push_str(match outcome {
                    Ok(true) => lang.t("已复制到目标", "Copied to target"),
                    Ok(false) => lang.t("目标内容已一致", "Target matches"),
                    Err(issue) => failure(issue, lang),
                });
                Installation::new(*cli, dest, outcome)
            });
            result.paths.push(path);
            result.updates.push((origin, install));
            result
                .results
                .push((format!("{} · {message}", bundle.name), ok));
        }
        result
    }
}

pub(super) fn failure(issue: Issue, lang: Language) -> &'static str {
    match issue {
        Issue::Changed => lang.t(
            "目标存在不同内容，未覆盖",
            "Target differs. Nothing overwritten.",
        ),
        Issue::Unsafe => lang.t(
            "路径不安全、包含链接或嵌套 Skill，或不是本机目录",
            "Unsafe path, link, nested skill or non-local directory",
        ),
        Issue::Limit => lang.t("目录超过大小或深度限制", "Size or depth limit exceeded"),
        Issue::Format => lang.t(
            "SKILL.md 缺失或不是有效的 UTF-8 文本",
            "Missing or invalid UTF-8 SKILL.md",
        ),
        _ => lang.t(
            "写入或复核失败，检查目录、权限及占用后重试",
            "Could not write or verify. Check the path and permissions, then retry.",
        ),
    }
}

// 仅将已校验的内容写入同卷临时目录；Windows 目录重命名不能覆盖既有目录。
// 固定祖先句柄直至发布结束；同一提交重试按文件内容判断，不信任旧标记。
fn publish_one(
    root: &Path,
    dest: &Path,
    bundle: &Bundle,
    #[cfg(target_os = "macos")] preview: &[File],
) -> Result<bool, Issue> {
    if !deploy::allowed(&bundle.name)
        || bundle.name.starts_with('.')
        || dest.file_name().and_then(|s| s.to_str()) != Some(&bundle.name)
    {
        return Err(Issue::Unsafe);
    }
    let parent = dest.parent().ok_or(Issue::Unsafe)?;
    let mut held = deploy::lock_root(root, false)?;
    #[cfg(target_os = "macos")]
    deploy::verify_parents(preview, &held)?;
    let mut path = root.to_owned();
    for part in parent
        .strip_prefix(root)
        .map_err(|_| Issue::Unsafe)?
        .components()
    {
        let std::path::Component::Normal(name) = part else {
            return Err(Issue::Unsafe);
        };
        path.push(name);
        #[cfg(target_os = "macos")]
        {
            let parent = held.last().ok_or(Issue::Unsafe)?;
            let dir = match mac::directory_at(parent, name) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    mac::create_directory_at(parent, name)?
                }
                Err(e) => return Err(e.into()),
            };
            held.push(dir);
        }
        #[cfg(not(target_os = "macos"))]
        if deploy::exists(&path)? {
            held.extend(deploy::lock_root(&path, false)?);
        } else {
            held.push(deploy::new_dir(&path)?);
        }
    }
    if deploy::exists(dest)? {
        return if deploy::tree(dest)? == bundle.files {
            Ok(false)
        } else {
            Err(Issue::Changed)
        };
    }
    for item in bundle.files.keys() {
        let safe = item.components().all(|part| {
            let std::path::Component::Normal(name) = part else {
                return false;
            };
            name.to_str()
                .is_some_and(|s| deploy::allowed(s) && !s.starts_with('.'))
        });
        if !safe {
            return Err(Issue::Unsafe);
        }
    }
    #[cfg(target_os = "macos")]
    {
        deploy::verify_parents(&held, &deploy::lock_root(parent, false)?)?;
        deploy::publish_tree_at(held.last().ok_or(Issue::Unsafe)?, dest, &bundle.files)?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let stage = tempfile::Builder::new()
            .prefix(".fardock-skill-")
            .tempdir_in(root)?;
        let mut locks = deploy::lock_root(stage.path(), false)?;
        for (item, data) in &bundle.files {
            let output = stage.path().join(item);
            match data {
                Some(bytes) => deploy::write_new(&output, bytes)?,
                None => locks.push(deploy::new_dir(&output)?),
            }
        }
        if deploy::tree(stage.path())? != bundle.files {
            return Err(Issue::Incomplete);
        }
        drop(locks);
        let _parent_guard = deploy::publish_parent(parent)?;
        held.pop();
        fs::rename(stage.path(), dest)?;
        let _ = stage.keep();
    }
    if deploy::tree(dest)? != bundle.files {
        return Err(Issue::Incomplete);
    }
    Ok(true)
}
