//! A record describes a completed operation, never current CLI loading or file ownership.
use super::{
    Workspace,
    controls::{CLIS, cli_icon},
    local,
};
use crate::{
    editor::tool_icon,
    model::{Language, Tool},
    style::*,
};
use gpui::{Context, Div, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const MAX_TARGETS: usize = 8;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(transparent)]
pub(super) struct Records(BTreeMap<PathBuf, Record>);

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Record {
    github: Option<Origin>,
    installs: Vec<Installation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Origin {
    pub repository: String,
    pub reference: String,
    pub directory: String,
    pub commit: String,
    pub version: String,
    pub description: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Copy,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Copied,
    Identical,
    Conflict,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Installation {
    cli: Tool,
    target: PathBuf,
    requested: Mode,
    actual: Option<Mode>,
    outcome: Outcome,
}

impl Installation {
    pub fn new(cli: Tool, target: PathBuf, result: Result<bool, super::deploy::Issue>) -> Self {
        let outcome = match result {
            Ok(true) => Outcome::Copied,
            Ok(false) => Outcome::Identical,
            Err(super::deploy::Issue::Changed) => Outcome::Conflict,
            Err(_) => Outcome::Failed,
        };
        Self {
            cli,
            target,
            requested: Mode::Copy,
            actual: (outcome == Outcome::Copied).then_some(Mode::Copy),
            outcome,
        }
    }

    fn success(&self) -> bool {
        matches!(self.outcome, Outcome::Copied | Outcome::Identical)
    }

    fn status(&self, lang: Language) -> &'static str {
        match self.outcome {
            Outcome::Copied => lang.t("已复制", "Copied"),
            Outcome::Identical => lang.t("内容一致", "Matched"),
            Outcome::Conflict => lang.t("同名冲突", "Conflict"),
            Outcome::Failed => lang.t("复制或复核失败", "Copy or check failed"),
        }
    }

    fn same_target(&self, other: &Self) -> bool {
        self.cli == other.cli && local::same_path(&self.target, &other.target)
    }

    fn valid(&self, dir: &Path) -> bool {
        matches!(self.cli, Tool::Claude | Tool::Codex)
            && local::local_path(&self.target)
            && self
                .target
                .file_name()
                .zip(dir.file_name())
                .is_some_and(|(target, source)| {
                    local::same_path(Path::new(target), Path::new(source))
                })
            && self.target.parent().is_some_and(|p| p.ends_with("skills"))
            && self.actual.is_some() == (self.outcome == Outcome::Copied)
    }
}

fn clean(s: &str) -> bool {
    !s.chars()
        .any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

// Only bounded single-line front matter; do not interpret YAML tags, expressions or blocks.
pub(super) fn front_matter(body: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut lines = body.trim_start_matches('\u{feff}').lines();
    let count = if lines.next().map(str::trim) == Some("---") {
        128
    } else {
        0
    };
    lines
        .take(count)
        .take_while(|line| line.trim() != "---")
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim_end(), value.trim().trim_matches(['"', '\''])))
}

pub(super) fn metadata(body: &str) -> (String, String) {
    let mut version = String::new();
    let mut description = String::new();
    let mut metadata = false;
    for (key, value) in front_matter(body) {
        let root = !key.starts_with(char::is_whitespace);
        if root {
            metadata = key == "metadata" && value.is_empty();
        }
        if value.is_empty()
            || !clean(value)
            || value.starts_with(['>', '|', '!', '&', '*', '{', '['])
        {
            continue;
        }
        match key.trim() {
            "version" if root || metadata => version = value.chars().take(64).collect(),
            "description" if root => description = value.chars().take(512).collect(),
            _ => {}
        }
    }
    (version, description)
}

impl Origin {
    fn valid(&self) -> bool {
        self.commit.len() == 40
            && self.commit.bytes().all(|c| c.is_ascii_hexdigit())
            && self.repository.len() <= 257
            && self.repository.split('/').count() == 2
            && self.repository.split('/').all(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            })
            && !self.reference.is_empty()
            && self.reference.len() <= 256
            && clean(&self.reference)
            && self.directory.len() <= 1024
            && clean(&self.directory)
            && self.version.chars().count() <= 64
            && clean(&self.version)
            && self.description.chars().count() <= 512
            && clean(&self.description)
    }

    fn label(&self) -> String {
        format!(
            "{} @ {} · {}",
            self.repository,
            self.reference,
            self.commit.get(..12).unwrap_or_default()
        )
    }
}

impl Records {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn valid(&self, skills: &[PathBuf]) -> bool {
        self.0.len() <= skills.len()
            && self.0.iter().all(|(path, record)| {
                skills.contains(path)
                    && record.github.as_ref().is_none_or(Origin::valid)
                    && (record.github.is_some() || !record.installs.is_empty())
                    && record.installs.len() <= MAX_TARGETS
                    && record.installs.iter().enumerate().all(|(i, entry)| {
                        entry.valid(path)
                            && !record.installs[..i]
                                .iter()
                                .any(|prior| prior.same_target(entry))
                    })
            })
    }

    pub fn remove(&mut self, dir: &Path) {
        self.0.remove(dir);
    }

    pub fn search(&self, dir: &Path) -> String {
        let Some(record) = self.0.get(dir) else {
            return String::new();
        };
        let mut search = record.github.as_ref().map_or_else(String::new, |origin| {
            format!(
                "GitHub {} {} {} {} {} {}",
                origin.repository,
                origin.reference,
                origin.directory,
                origin.commit,
                origin.version,
                origin.description
            )
        });
        for entry in &record.installs {
            search.push(' ');
            search.push_str(entry.cli.label());
        }
        search
    }

    pub fn counts(&self) -> usize {
        self.0
            .values()
            .flat_map(|record| &record.installs)
            .filter(|entry| entry.success())
            .count()
    }

    pub fn update(&mut self, path: &Path, origin: Option<Origin>, install: Option<Installation>) {
        let record = self.0.entry(path.to_owned()).or_default();
        if let Some(origin) = origin {
            record.github = Some(origin);
        }
        if let Some(install) = install {
            record.installs.retain(|entry| !entry.same_target(&install));
            record.installs.insert(0, install);
            record.installs.truncate(MAX_TARGETS);
        }
    }
}

impl Workspace {
    pub(super) fn skill_metadata(&self, dir: &Path, p: Theme, _: &Context<Self>) -> Div {
        let origin = self
            .prefs
            .extensions
            .records
            .0
            .get(dir)
            .and_then(|r| r.github.as_ref());
        let label = origin.map_or_else(|| dir.display().to_string(), Origin::label);
        let source = row()
            .gap(px(6.))
            .min_w_0()
            .child(p.badge(if origin.is_some() {
                "GitHub"
            } else {
                self.t("本地", "Local")
            }))
            .when_some(origin.filter(|s| !s.version.is_empty()), |el, s| {
                el.child(text(&s.version, 12., p.accent).max_w(px(76.)).truncate())
            })
            .child(
                text(&label, 12., p.sub)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .id(format!("skill-source-{}", dir.display()))
                    .tooltip(p.tip(format!("{label}\n{}", dir.display()))),
            );
        col()
            .gap(px(3.))
            .min_w_0()
            .when_some(origin.filter(|s| !s.description.is_empty()), |el, s| {
                el.child(text(&s.description, 12., p.sub).truncate())
            })
            .child(source)
    }

    pub(super) fn skill_installs(&self, dir: &Path, p: Theme, cx: &Context<Self>) -> Div {
        let record = self.prefs.extensions.records.0.get(dir);
        row()
            .gap(px(5.))
            .flex_none()
            .children(CLIS.into_iter().enumerate().map(|(i, cli)| {
                let recent = record.and_then(|r| {
                    let home = self.extensions.native.homes[i].as_ref()?;
                    let target = home.join("skills").join(dir.file_name()?);
                    r.installs
                        .iter()
                        .find(|entry| entry.cli == cli && local::same_path(&entry.target, &target))
                });
                let last =
                    recent.map_or(self.t("未记录", "No record"), |r| r.status(self.lang()));
                let tip = format!(
                    "{} · {}: {last}\n{}",
                    cli.label(),
                    self.t("上次结果", "Last result"),
                    self.t(
                        "预览并确认复制到此 CLI；不执行或卸载",
                        "Review a copy to this CLI. Does not run or uninstall."
                    )
                );
                let path = dir.to_owned();
                cli_icon(
                    format!("copy-{}-{}", cli.command(), dir.display()),
                    cli,
                    recent.is_some_and(|r| r.success()),
                    p,
                )
                .cursor_pointer()
                .when(recent.is_some_and(|r| !r.success()), |el| {
                    el.border_1().border_color(rgb(p.red)).opacity(1.)
                })
                .hover(move |el| el.bg(rgb(p.hover)).opacity(1.))
                .tooltip(p.tip(tip))
                .on_click(
                    cx.listener(move |ui, _, _, cx| ui.review_skill_copy(path.clone(), cli, cx)),
                )
            }))
    }

    pub(super) fn skill_provenance(
        &self,
        dir: &Path,
        body: &str,
        p: Theme,
        _: &Context<Self>,
    ) -> Div {
        let record = self.prefs.extensions.records.0.get(dir);
        let origin = record.and_then(|r| r.github.as_ref());
        let installs = record.map_or(&[][..], |r| r.installs.as_slice());
        let (version, description) = origin.map_or_else(
            || metadata(body),
            |s| (s.version.clone(), s.description.clone()),
        );
        let source = origin.map_or_else(
            || {
                self.t(
                    "本地引用 · 无 GitHub 来源记录",
                    "Local reference · No GitHub origin recorded",
                )
                .to_owned()
            },
            |s| {
                format!(
                    "GitHub · {} @ {} · /{}",
                    s.repository, s.reference, s.directory
                )
            },
        );
        let caption = if installs.is_empty() {
            self.t("暂无 CLI 安装记录", "No CLI installations recorded")
        } else {
            self.t(
                "CLI 安装记录 · 最近一次操作结果，不代表当前磁盘或加载状态",
                "CLI installation records · Last operations, not current disk or load state",
            )
        };
        col()
            .gap(px(7.))
            .min_w_0()
            .child(
                row()
                    .gap(px(7.))
                    .when(!version.is_empty(), |el| {
                        el.child(p.badge(version).max_w(px(112.)).truncate())
                    })
                    .child(
                        text(&source, 13., p.text)
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .id(format!("skill-origin-{}", dir.display()))
                            .tooltip(p.tip(source)),
                    ),
            )
            .when_some(origin, |el, s| {
                let commit = format!("{} · {}", self.t("入库提交", "Imported commit"), s.commit);
                el.child(text(commit, 12., p.sub).font_family(crate::platform::CODE_FONT))
            })
            .when(!description.is_empty(), |el| {
                el.child(text(description, 12., p.sub))
            })
            .child(text(caption, 12., p.muted))
            .children(installs.iter().map(|entry| self.install_row(entry, p)))
    }

    fn install_row(&self, entry: &Installation, p: Theme) -> Div {
        let requested = match entry.requested {
            Mode::Copy => self.t("请求: 复制", "Requested: Copy"),
        };
        let actual = match entry.actual {
            Some(Mode::Copy) => self.t("复制", "Copy"),
            None if entry.outcome == Outcome::Identical => self.t("未写入", "No write"),
            None => self.t("未确认", "Unconfirmed"),
        };
        let modes = format!("{requested} · {}: {actual}", self.t("实际", "Actual"));
        let color = if entry.success() { p.green } else { p.red };
        col()
            .gap(px(4.))
            .p(px(9.))
            .rounded_md()
            .bg(rgb(p.rail))
            .child(
                row()
                    .gap(px(7.))
                    .flex_wrap()
                    .child(tool_icon(entry.cli, p))
                    .child(text(entry.cli.label(), 13., p.text))
                    .child(p.badge(entry.status(self.lang())).text_color(rgb(color)))
                    .child(text(modes, 12., p.sub)),
            )
            .child(text(entry.target.display().to_string(), 12., p.sub))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_header_ignores_unrelated_nested_values_and_untrusted_control_text() {
        let (version, description) = metadata(
            "---\nversion: \"2026.1\"\nother:\n  version: wrong\ndescription: demo: test\n---\nversion: ignored",
        );
        assert_eq!(version, "2026.1");
        assert_eq!(description, "demo: test");
        assert_eq!(
            metadata("description: not-front-matter"),
            Default::default()
        );
        assert_eq!(
            metadata("---\ndescription: >\n  top secret\nversion: !tag\n---"),
            Default::default()
        );
        assert_eq!(
            metadata("---\nversion: test\u{202e}bad\n---"),
            Default::default()
        );
    }

    #[test]
    fn installation_identity_includes_home_and_tool_but_not_repeat_attempts() -> anyhow::Result<()>
    {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("demo");
        let target = |home: &str| temp.path().join(home).join("skills/demo");
        let mut records = Records::default();
        for home in ["a", "b", "b"] {
            records.update(
                &path,
                None,
                Some(Installation::new(Tool::Codex, target(home), Ok(true))),
            );
        }
        records.update(
            &path,
            None,
            Some(Installation::new(Tool::Claude, target("b"), Ok(true))),
        );
        assert_eq!(records.counts(), 3);
        assert!(records.valid(std::slice::from_ref(&path)));
        records.update(
            &path,
            None,
            Some(Installation::new(
                Tool::Codex,
                target("a"),
                Err(crate::extensions::deploy::Issue::Io),
            )),
        );
        assert_eq!(records.counts(), 2);
        let mut invalid = records.clone();
        invalid.0.get_mut(&path).unwrap().installs[0].actual = Some(Mode::Copy);
        assert!(!invalid.valid(std::slice::from_ref(&path)));
        records.update(
            &path,
            None,
            Some(Installation::new(Tool::Cmd, target("c"), Ok(true))),
        );
        assert!(!records.valid(&[path]));
        Ok(())
    }
}
