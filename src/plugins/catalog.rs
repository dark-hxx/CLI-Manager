//! On-demand local catalog. Discovery never registers a package or keeps an extracted tree.
use super::{
    Manifest,
    host::Host,
    registry::{Preview, Registry, Store},
};
use crate::local_fs::local_drive_metadata;
use anyhow::{Context, Result, ensure};
use semver::Version;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(test)]
mod tests;

const MAX_ENTRIES: usize = 4096;
const MAX_PACKAGES: usize = 64;
const SCAN_BUDGET: Duration = Duration::from_secs(15);

fn newer(candidate: &str, installed: &str) -> bool {
    match (Version::parse(candidate), Version::parse(installed)) {
        (Ok(candidate), Ok(installed)) => candidate.cmp_precedence(&installed).is_gt(),
        _ => false,
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Candidate {
    pub manifest: Manifest,
    pub(crate) origin: super::trust::Origin,
    pub path: PathBuf,
    pub(super) release: Option<super::store::Release>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Catalog {
    pub directory: PathBuf,
    pub serial: Option<u64>,
    /// One row per unambiguous release, ordered by plugin ID and descending SemVer.
    pub entries: Vec<Candidate>,
    pub warnings: Vec<String>,
    pub offline: bool,
    /// The community directory could not be refreshed. What is listed from it may be out of date.
    pub community_stale: bool,
    /// Listed releases this version of the app can't read. They need a newer app.
    pub newer: usize,
    /// Releases removed by platform/host checks, never installation candidates.
    pub(super) incompatible: Vec<(String, String)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UpdateStatus {
    Current,
    Missing,
    DifferentSource,
    Incompatible,
    Incomplete,
}

impl Candidate {
    pub(crate) fn same_source(&self, item: &super::Item) -> bool {
        super::trust::succeeds(&item.manifest.id, item.origin, self.origin)
    }

    /// Published by its author, not by us.
    pub(crate) fn community(&self) -> bool {
        self.origin == super::trust::Origin::Community
    }

    /// The author's repository, for a community release.
    pub(crate) fn author_repository(&self) -> Option<&str> {
        self.release
            .as_ref()
            .filter(|_| self.community())
            .map(|r| r.repository.as_str())
    }

    pub(crate) fn online(&self) -> bool {
        self.release.is_some()
    }
    pub(crate) fn size_label(&self) -> String {
        match self.release.as_ref().map_or(0, |r| r.size) {
            n @ 0..1024 => format!("{n} B"),
            n @ 1024..1048576 => format!("{:.1} KiB", n as f64 / 1024.),
            n => format!("{:.2} MiB", n as f64 / 1048576.),
        }
    }
    pub(crate) fn source(&self) -> String {
        self.release.as_ref().map_or_else(
            || self.path.display().to_string(),
            |r| {
                let size = self.size_label();
                format!("{} · {} · {size}", r.repository, r.tag)
            },
        )
    }
}

impl Catalog {
    // No eligible upgrade does not by itself mean that this version is current.
    pub(crate) fn no_update_reason(&self, item: &super::Item) -> UpdateStatus {
        let m = &item.manifest;
        let community = item.origin == super::trust::Origin::Community;
        if self.offline || (community && self.community_stale) {
            return UpdateStatus::Incomplete;
        }
        let mut matching = self.versions(&m.id).filter(|c| c.same_source(item));
        if let Some(first) = matching.next() {
            if first.manifest.kind != m.kind
                || first.manifest.compatible().is_err()
                || self
                    .incompatible
                    .iter()
                    .any(|(id, v)| id == &m.id && newer(v, &m.version))
            {
                return UpdateStatus::Incompatible;
            }
            if self.warnings.is_empty() {
                return UpdateStatus::Current;
            }
            return UpdateStatus::Incomplete;
        }
        if self.versions(&m.id).next().is_some() {
            UpdateStatus::DifferentSource
        } else if self.incompatible.iter().any(|(id, _)| id == &m.id) {
            UpdateStatus::Incompatible
        } else if !self.warnings.is_empty() {
            UpdateStatus::Incomplete
        } else {
            UpdateStatus::Missing
        }
    }

    pub(crate) fn update_for(&self, item: &super::Item) -> Option<&Candidate> {
        self.entries.iter().find(move |candidate| {
            candidate.manifest.id == item.manifest.id
                && candidate.same_source(item)
                && candidate.manifest.kind == item.manifest.kind
                && candidate.manifest.compatible().is_ok()
                && newer(&candidate.manifest.version, &item.manifest.version)
        })
    }

    pub(crate) fn latest(&self) -> impl Iterator<Item = &Candidate> {
        self.entries
            .chunk_by(|a, b| a.manifest.id == b.manifest.id)
            .map(|versions| &versions[0])
    }

    pub(crate) fn versions<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Candidate> {
        self.entries.iter().filter(move |c| c.manifest.id == id)
    }

    /// Add the community directory behind the official one. An ID we publish is never theirs.
    pub(super) fn merge(&mut self, other: Catalog) {
        let own: std::collections::HashSet<String> = self
            .entries
            .iter()
            .map(|c| c.manifest.id.clone())
            .chain(self.incompatible.iter().map(|(id, _)| id.clone()))
            .collect();
        let theirs = |id: &str| !own.contains(id) && !id.starts_with("cli-manager.");
        self.entries
            .extend(other.entries.into_iter().filter(|c| theirs(&c.manifest.id)));
        self.incompatible
            .extend(other.incompatible.into_iter().filter(|(id, _)| theirs(id)));
        self.warnings.extend(other.warnings);
        self.newer += other.newer;
    }

    pub(super) fn group_releases(&mut self, mut releases: Vec<(Version, Candidate)>) {
        releases.sort_by(|(va, a), (vb, b)| {
            a.manifest
                .id
                .cmp(&b.manifest.id)
                .then_with(|| vb.cmp_precedence(va))
        });
        for group in releases.chunk_by(|a, b| a.1.manifest.id == b.1.manifest.id) {
            let first = &group[0].1.manifest;
            if group.iter().any(|(_, c)| c.manifest.kind != first.kind) {
                self.warnings.push(format!(
                    "{}: 同一 ID 存在不同类型，已忽略 / Conflicting plugin types",
                    first.id
                ));
                continue;
            }
            // Build metadata is not part of upgrade precedence. Never let directory
            // enumeration order decide which of two conflicting packages to install.
            for versions in group.chunk_by(|a, b| a.0.cmp_precedence(&b.0).is_eq()) {
                let candidate = &versions[0].1;
                if versions
                    .iter()
                    .any(|(_, c)| c.manifest != candidate.manifest || c.origin != candidate.origin)
                {
                    self.warnings.push(format!(
                        "{} v{}: 版本内容冲突，已忽略 / Conflicting releases",
                        first.id, candidate.manifest.version
                    ));
                } else {
                    self.entries.push(candidate.clone());
                }
            }
        }
    }
}

impl Store {
    pub(super) fn scan(&self, directory: &Path) -> Result<Catalog> {
        ensure!(
            local_drive_metadata(directory).is_some_and(|m| m.is_dir()),
            "请选择无链接的本地目录 / Select a local directory without links"
        );
        let start = Instant::now();
        let mut paths = Vec::new();
        let files = fs::read_dir(directory).context("无法读取插件目录 / Cannot read catalog")?;
        for (i, entry) in files.enumerate() {
            // Never report a partial scan as complete: an omitted release may conflict.
            ensure!(
                i < MAX_ENTRIES,
                "目录条目超过 {MAX_ENTRIES} / Too many directory entries"
            );
            let path = entry?.path();
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("fdplug"))
            {
                ensure!(
                    paths.len() < MAX_PACKAGES,
                    "每次最多扫描 {MAX_PACKAGES} 个插件包 / Package limit: {MAX_PACKAGES}"
                );
                paths.push(path);
            }
        }
        paths.sort();
        let mut catalog = Catalog {
            directory: directory.to_owned(),
            ..Default::default()
        };
        let mut releases = Vec::new();
        // Use the regular preview verifier but not the user's installed versions:
        // older/equal releases belong in version history too. Drop each stage immediately.
        let empty = Registry::default();
        for path in paths {
            ensure!(
                start.elapsed() < SCAN_BUDGET,
                "扫描超时，请减少插件包数量 / Scan timed out; try a smaller folder"
            );
            match self.inspect(&empty, &path) {
                Ok(preview) => {
                    let version = Version::parse(&preview.version)?;
                    releases.push((
                        version,
                        Candidate {
                            manifest: (*preview).clone(),
                            origin: preview.origin,
                            path,
                            release: None,
                        },
                    ));
                }
                Err(error) => catalog.warnings.push(format!(
                    "{:?}: {error:#}",
                    path.file_name().unwrap_or_default()
                )),
            }
        }
        catalog.group_releases(releases);
        Ok(catalog)
    }
}

impl Host {
    pub(super) fn inspect_candidate(&self, candidate: &Candidate) -> Result<Preview> {
        let preview = self.inspect(&candidate.path)?;
        ensure!(
            *preview == candidate.manifest && preview.origin == candidate.origin,
            "目录中的插件已变化，请刷新 / Catalog package changed; refresh first"
        );
        Ok(preview)
    }
}
