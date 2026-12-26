use crate::{
    files::markdown_blocks,
    model::Language,
    online::{GITHUB_LATEST_RELEASE_URL, RELEASE_MANIFEST_URL, ReleaseFetchError, release_get},
    style::*,
    workspace::Workspace,
};
use gpui::{Context, Div, FontWeight, Pixels, div, prelude::*, px, rgb, rgba};
use serde::Deserialize;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use url::Url;

const REPOSITORY_URL: &str = "https://github.com/dark-hxx/CLI-Manager";
const MANUAL_URL: &str = "https://github.com/dark-hxx/CLI-Manager/blob/master/docs/%E5%8A%9F%E8%83%BD%E6%B8%85%E5%8D%95.md";
const AUTHOR_URL: &str = "https://github.com/dark-hxx";
const RELEASES_URL: &str = "https://github.com/dark-hxx/CLI-Manager/releases";
const LATEST_RELEASE_URL: &str = "https://github.com/dark-hxx/CLI-Manager/releases/latest";
const MAX_RELEASE_NOTES_CHARS: usize = 1200;
const MAX_RELEASE_BYTES: usize = 512 * 1024;

const PROJECT_HIGHLIGHTS: [(&str, &str); 4] = [
    (
        "多项目 PTY 终端管理",
        "Multi-project PTY terminal management",
    ),
    (
        "Claude Code / Codex CLI 集成",
        "Claude Code / Codex CLI integration",
    ),
    (
        "历史会话 Diff 与用量分析",
        "History Diff and usage analysis",
    ),
    (
        "供应商切换与本地备份",
        "Provider switching and local backup",
    ),
];

#[derive(Default)]
pub(crate) struct AboutState {
    pub(super) scroll: gpui::ScrollHandle,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    status: UpdateStatus,
}

impl Drop for AboutState {
    fn drop(&mut self) {
        if let Some(flag) = &self.cancel {
            flag.store(false, Ordering::Release);
        }
    }
}

#[derive(Default)]
enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(Box<ReleaseInfo>),
    Error(UpdateError),
}

pub(crate) struct ReleaseInfo {
    version: String,
    published_date: Option<jiff::civil::Date>,
    raw_date: String,
    release_url: String,
    notes_blocks: Vec<markdown_blocks::Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateError {
    ProxyInvalid,
    ManifestUnavailable,
    RateLimited,
    Network,
}

impl UpdateError {
    fn message(self, ui: &Workspace) -> &'static str {
        match self {
            Self::ProxyInvalid => ui.t(
                "全局代理配置无效或凭据无法读取，请检查代理配置后重试。",
                "Global proxy settings or credentials are invalid. Check proxy settings and retry.",
            ),
            Self::ManifestUnavailable => ui.t(
                "当前 Release 还没有可用更新清单，请稍后再试或前往 Release 页面查看。",
                "No release manifest is currently available. Try again later or check the Release page.",
            ),
            Self::RateLimited => ui.t(
                "请求过于频繁（GitHub API 限流），请稍后重试或查看 Release 页面。",
                "Rate limited by GitHub API. Retry later or open the Release page.",
            ),
            Self::Network => ui.t(
                "检查更新失败，请检查网络或代理设置后重试。",
                "Failed to check for updates. Check your network or proxy and retry.",
            ),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ResolveFailure {
    Cancelled,
    Error(UpdateError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FetchFailure {
    Cancelled,
    ProxyInvalid,
    HttpStatus(u16),
    Network,
}

impl From<ReleaseFetchError> for FetchFailure {
    fn from(value: ReleaseFetchError) -> Self {
        match value {
            ReleaseFetchError::Cancelled => Self::Cancelled,
            ReleaseFetchError::ProxyInvalid => Self::ProxyInvalid,
            ReleaseFetchError::HttpStatus(code) => Self::HttpStatus(code),
            ReleaseFetchError::InvalidEndpoint | ReleaseFetchError::Network => Self::Network,
        }
    }
}

#[derive(Deserialize)]
struct TauriManifest {
    version: String,
    #[serde(default)]
    pub_date: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    draft: bool,
}

struct RawRelease {
    version: semver::Version,
    raw_date: String,
    notes: String,
    release_url: String,
}

fn parse_semver(raw: &str) -> Option<semver::Version> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    semver::Version::parse(stripped).ok()
}

fn release_tag_url(version: &semver::Version) -> String {
    format!("{RELEASES_URL}/tag/V{version}")
}

fn validated_release_url(candidate: Option<&str>, version: &semver::Version) -> String {
    if let Some(raw) = candidate.map(str::trim)
        && !raw.is_empty()
        && !raw.chars().any(char::is_control)
        && let Ok(url) = Url::parse(raw)
        && url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path().starts_with("/dark-hxx/CLI-Manager/releases/")
    {
        return url.into();
    }
    release_tag_url(version)
}

fn trim_release_notes(notes: &str) -> String {
    let trimmed = notes.trim();
    let mut chars = trimmed.char_indices();
    if let Some((cutoff, _)) = chars.nth(MAX_RELEASE_NOTES_CHARS) {
        let prefix = trimmed[..cutoff].trim_end();
        return format!("{prefix}...");
    }
    trimmed.to_owned()
}

fn parse_release_date(raw: &str) -> Option<jiff::civil::Date> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(ts) = trimmed.parse::<jiff::Timestamp>() {
        return Some(ts.to_zoned(jiff::tz::TimeZone::system()).date());
    }
    trimmed
        .get(..10)
        .and_then(|date| date.parse::<jiff::civil::Date>().ok())
}

fn month_name(month: i8) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "",
    }
}

fn format_date(date: Option<jiff::civil::Date>, raw: &str, lang: Language) -> String {
    if let Some(d) = date {
        return match lang {
            Language::Chinese => format!("{}年{}月{}日", d.year(), d.month(), d.day()),
            Language::English => format!("{} {}, {}", month_name(d.month()), d.day(), d.year()),
        };
    }
    raw.trim().to_owned()
}

fn parse_tauri_manifest(bytes: &[u8]) -> Result<RawRelease, ()> {
    let doc: TauriManifest = serde_json::from_slice(bytes).map_err(|_| ())?;
    let version = parse_semver(&doc.version).ok_or(())?;
    let release_url = release_tag_url(&version);
    Ok(RawRelease {
        version,
        raw_date: doc.pub_date.unwrap_or_default().trim().to_owned(),
        notes: doc.notes.unwrap_or_default(),
        release_url,
    })
}

fn parse_github_release(bytes: &[u8]) -> Result<RawRelease, ()> {
    let doc: GithubRelease = serde_json::from_slice(bytes).map_err(|_| ())?;
    if doc.draft {
        return Err(());
    }
    let version = parse_semver(&doc.tag_name).ok_or(())?;
    let release_url = validated_release_url(doc.html_url.as_deref(), &version);
    Ok(RawRelease {
        version,
        raw_date: doc.published_at.unwrap_or_default().trim().to_owned(),
        notes: doc.body.unwrap_or_default(),
        release_url,
    })
}

fn evaluate_release(current: &semver::Version, raw: RawRelease) -> Option<ReleaseInfo> {
    if raw.version <= *current {
        return None;
    }
    let notes = trim_release_notes(&raw.notes);
    let notes_blocks = if notes.is_empty() {
        Vec::new()
    } else {
        markdown_blocks::parse(&notes)
    };
    let published_date = parse_release_date(&raw.raw_date);
    Some(ReleaseInfo {
        version: raw.version.to_string(),
        published_date,
        raw_date: raw.raw_date,
        release_url: raw.release_url,
        notes_blocks,
    })
}

fn map_fetch_failure(failure: FetchFailure) -> Result<UpdateError, ()> {
    match failure {
        FetchFailure::Cancelled => Err(()),
        FetchFailure::ProxyInvalid => Ok(UpdateError::ProxyInvalid),
        FetchFailure::HttpStatus(403 | 429) => Ok(UpdateError::RateLimited),
        FetchFailure::HttpStatus(404 | 410) => Ok(UpdateError::ManifestUnavailable),
        FetchFailure::HttpStatus(_) | FetchFailure::Network => Ok(UpdateError::Network),
    }
}

fn resolve_update_with<F>(
    current: &semver::Version,
    current_flag: &dyn Fn() -> bool,
    mut fetch: F,
) -> Result<Option<ReleaseInfo>, ResolveFailure>
where
    F: FnMut(&str) -> Result<Vec<u8>, FetchFailure>,
{
    if !current_flag() {
        return Err(ResolveFailure::Cancelled);
    }
    let primary_error = match fetch(RELEASE_MANIFEST_URL) {
        Ok(bytes) => {
            if let Ok(raw) = parse_tauri_manifest(&bytes) {
                return Ok(evaluate_release(current, raw));
            }
            UpdateError::ManifestUnavailable
        }
        Err(FetchFailure::Cancelled) => return Err(ResolveFailure::Cancelled),
        Err(FetchFailure::ProxyInvalid) => {
            return Err(ResolveFailure::Error(UpdateError::ProxyInvalid));
        }
        Err(other) => map_fetch_failure(other).map_err(|()| ResolveFailure::Cancelled)?,
    };

    if !current_flag() {
        return Err(ResolveFailure::Cancelled);
    }
    match fetch(GITHUB_LATEST_RELEASE_URL) {
        Ok(bytes) => match parse_github_release(&bytes) {
            Ok(raw) => Ok(evaluate_release(current, raw)),
            Err(()) => Err(ResolveFailure::Error(UpdateError::ManifestUnavailable)),
        },
        Err(FetchFailure::Cancelled) => Err(ResolveFailure::Cancelled),
        Err(FetchFailure::ProxyInvalid) => Err(ResolveFailure::Error(UpdateError::ProxyInvalid)),
        Err(other) => {
            let fallback_error =
                map_fetch_failure(other).map_err(|()| ResolveFailure::Cancelled)?;
            let chosen = match (primary_error, fallback_error) {
                (_, UpdateError::RateLimited) => UpdateError::RateLimited,
                (UpdateError::Network, UpdateError::ManifestUnavailable) => UpdateError::Network,
                (_, err) => err,
            };
            Err(ResolveFailure::Error(chosen))
        }
    }
}

fn about_subsurface(p: Theme) -> u32 {
    if p.light_surface() {
        super::mix(p.panel, p.bg, 35)
    } else {
        super::mix(p.bg, p.text, 3)
    }
}

fn section_header(title: &'static str, p: Theme, action: Option<Div>) -> Div {
    row()
        .px(px(2.))
        .justify_between()
        .gap(px(12.))
        .child(text(title, 12., p.sub).font_weight(FontWeight::SEMIBOLD))
        .when_some(action, |el, right| el.child(right))
}

fn version_chip(version: &str, p: Theme) -> Div {
    row()
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(rgb(p.settings_divider()))
        .bg(rgb(about_subsurface(p)))
        .px(px(9.))
        .py(px(3.))
        .child(
            text(format!("V{version}"), 11., p.text)
                .font_family(crate::platform::CODE_FONT)
                .font_weight(FontWeight::MEDIUM),
        )
}

fn link_text_button(
    id: &'static str,
    label: &'static str,
    color: u32,
    on_click: impl Fn(&mut Workspace, &mut Context<Workspace>) + 'static,
    cx: &Context<Workspace>,
) -> gpui::Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .border_b_1()
        .border_color(rgb(color))
        .hover(|s| s.border_color(gpui::transparent_black()))
        .child(text(label, 12., color))
        .on_click(cx.listener(move |ui, _, _, cx| on_click(ui, cx)))
}

impl Workspace {
    fn check_app_update(&mut self, cx: &mut Context<Self>) {
        if matches!(self.preferences.about.status, UpdateStatus::Checking) {
            return;
        }
        if let Some(prev) = self.preferences.about.cancel.take() {
            prev.store(false, Ordering::Release);
        }
        let Some(current) = parse_semver(env!("CARGO_PKG_VERSION")) else {
            self.preferences.about.status = UpdateStatus::Error(UpdateError::ManifestUnavailable);
            cx.notify();
            return;
        };
        let cancel = Arc::new(AtomicBool::new(true));
        let about = &mut self.preferences.about;
        about.generation = about.generation.wrapping_add(1);
        let generation = about.generation;
        about.cancel = Some(cancel.clone());
        about.status = UpdateStatus::Checking;
        let proxy = self.prefs.connections.market_proxy();
        cx.notify();

        let task = cx.background_spawn(async move {
            let active = || cancel.load(Ordering::Acquire);
            let outcome = resolve_update_with(&current, &active, |url| {
                release_get(&proxy, url, MAX_RELEASE_BYTES, &active).map_err(FetchFailure::from)
            });
            (cancel, outcome)
        });
        cx.spawn(async move |this, cx| {
            let (cancel, outcome) = task.await;
            let _ = this.update(cx, |ui, cx| {
                let about = &mut ui.preferences.about;
                if about.generation != generation || !cancel.load(Ordering::Acquire) {
                    return;
                }
                about.cancel = None;
                about.status = match outcome {
                    Ok(Some(info)) => UpdateStatus::Available(Box::new(info)),
                    Ok(None) => UpdateStatus::UpToDate,
                    Err(ResolveFailure::Error(err)) => UpdateStatus::Error(err),
                    Err(ResolveFailure::Cancelled) => return,
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn reset_app_update(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = self.preferences.about.cancel.take() {
            flag.store(false, Ordering::Release);
        }
        let about = &mut self.preferences.about;
        about.generation = about.generation.wrapping_add(1);
        about.status = UpdateStatus::Idle;
        cx.notify();
    }

    fn about_hero_card(&self, p: Theme) -> Div {
        let subsurface = about_subsurface(p);
        let description = self.t(
            "CLI-Manager 是面向 Claude Code / Codex CLI 的跨平台 AI CLI 增强工作台，用于集中管理多项目终端、会话历史、Diff 回看、用量分析、供应商切换和配置备份。",
            "CLI-Manager is a cross-platform AI CLI workspace for Claude Code and Codex CLI, covering multi-project terminals, session history, Diff review, usage analysis, provider switching, and configuration backup.",
        );
        p.settings_card().p(px(16.)).child(
            row()
                .items_start()
                .gap(px(14.))
                .child(
                    row()
                        .size(px(38.))
                        .flex_none()
                        .justify_center()
                        .rounded(px(9.))
                        .border_1()
                        .border_color(rgba((p.primary << 8) | 0x38))
                        .bg(rgba((p.primary << 8) | 0x1a))
                        .child(icon("Info", 18., p.primary)),
                )
                .child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .gap(px(6.))
                        .child(
                            row()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    text("CLI-Manager", 14., p.text)
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(version_chip(env!("CARGO_PKG_VERSION"), p)),
                        )
                        .child(
                            text(description, 12., p.sub)
                                .max_w(px(768.))
                                .line_height(gpui::rems(24. / 16.)),
                        )
                        .child(row().pt(px(6.)).flex_wrap().gap(px(6.)).children(
                            PROJECT_HIGHLIGHTS.iter().map(|&(zh, en)| {
                                row()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(rgb(p.settings_divider()))
                                    .bg(rgb(subsurface))
                                    .px(px(10.))
                                    .py(px(3.))
                                    .child(text(self.t(zh, en), 12., p.sub))
                            }),
                        )),
                ),
        )
    }

    fn about_updates_section(&self, p: Theme, cx: &Context<Self>) -> Div {
        let status = &self.preferences.about.status;
        let checking = matches!(status, UpdateStatus::Checking);
        let check_button = p
            .button("about-check-update", "")
            .h(px(32.))
            .px(px(12.))
            .rounded(px(7.))
            .bg(rgb(p.panel))
            .border_color(rgb(p.line))
            .when(checking, |el| el.opacity(0.6).cursor_default())
            .tooltip(p.tip(self.t(
                "检查最新发行版本（发现新版本后前往 Release 页面手动下载）",
                "Check latest release (download manually from the Release page)",
            )))
            .child(icon(REFRESH, 14., p.sub))
            .child(
                text(
                    if checking {
                        self.t("检查中...", "Checking...")
                    } else {
                        self.t("检查更新", "Check for Updates")
                    },
                    12.,
                    p.text,
                )
                .font_weight(FontWeight::MEDIUM),
            )
            .when(!checking, |el| {
                el.on_click(cx.listener(|ui, _, _, cx| ui.check_app_update(cx)))
            });

        let mut action_row = row().flex_wrap().gap(px(12.)).child(check_button);
        match status {
            UpdateStatus::UpToDate => {
                action_row =
                    action_row.child(row().gap(px(5.)).child(icon(CHECK, 14., p.green)).child(
                        text(self.t("已是最新版本", "Already up to date"), 12., p.green),
                    ));
            }
            UpdateStatus::Error(err) => {
                action_row = action_row.child(
                    row()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(icon("CircleAlert", 14., p.red))
                        .child(text(err.message(self), 12., p.red))
                        .child(link_text_button(
                            "about-retry-check",
                            self.t("重试", "Retry"),
                            p.red,
                            |ui, cx| ui.check_app_update(cx),
                            cx,
                        ))
                        .child(link_text_button(
                            "about-error-release",
                            self.t("查看 Release", "View Release"),
                            p.red,
                            |_, cx| cx.open_url(LATEST_RELEASE_URL),
                            cx,
                        )),
                );
            }
            _ => {}
        }

        let card = p
            .settings_card()
            .px(px(16.))
            .py(px(14.))
            .gap(px(12.))
            .child(action_row)
            .when_some(
                match status {
                    UpdateStatus::Available(info) => Some(info.as_ref()),
                    _ => None,
                },
                |el, info| el.child(self.about_release_card(info, p, cx)),
            );

        col()
            .flex_none()
            .gap(px(7.))
            .child(section_header(
                self.t("应用更新", "App Updates"),
                p,
                Some(version_chip(env!("CARGO_PKG_VERSION"), p)),
            ))
            .child(card)
    }

    fn about_release_card(&self, info: &ReleaseInfo, p: Theme, cx: &Context<Self>) -> Div {
        let subsurface = about_subsurface(p);
        let date_label = format_date(info.published_date, &info.raw_date, self.lang());
        let open_release = info.release_url.clone();
        let meta = col()
            .flex_1()
            .min_w(px(180.))
            .gap(px(4.))
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(
                        text(format!("V{}", info.version), 14., p.text)
                            .font_family(crate::platform::CODE_FONT)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(
                        row()
                            .rounded_full()
                            .px(px(8.))
                            .py(px(2.))
                            .bg(rgba((p.green << 8) | 0x26))
                            .child(
                                text(self.t("新版本可用", "New Version Available"), 11., p.green)
                                    .font_weight(FontWeight::MEDIUM),
                            ),
                    ),
            )
            .when(!date_label.is_empty(), |col| {
                col.child(text(
                    format!("{}{date_label}", self.t("发布日期：", "Release date: ")),
                    12.,
                    p.muted,
                ))
            });

        let download_button = p
            .primary("about-open-release")
            .h(px(32.))
            .px(px(12.))
            .rounded(px(7.))
            .child(icon("Download", 14., p.on_primary))
            .child(
                text(
                    self.t("前往 Release 下载", "Download on Release"),
                    12.,
                    p.on_primary,
                )
                .font_weight(FontWeight::MEDIUM),
            )
            .tooltip(p.tip(open_release.clone()))
            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&open_release)));

        col()
            .p(px(12.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(super::mix(p.line, p.accent, 35)))
            .bg(rgb(subsurface))
            .gap(px(10.))
            .child(
                row()
                    .items_start()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(meta)
                    .child(download_button),
            )
            .child(text(
                self.t(
                    "GPUI 桌面版暂不支持应用内自动安装，请前往 Release 页面手动下载。",
                    "In-app auto-installation is not available in the GPUI build. Download manually from the Release page.",
                ),
                12.,
                p.muted,
            ))
            .when(!info.notes_blocks.is_empty(), |card| {
                card.child(div().h(px(1.)).w_full().bg(rgb(p.settings_divider())))
                    .child(
                        col()
                            .gap(px(6.))
                            .child(
                                text(self.t("更新说明", "Release Notes"), 12., p.muted)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(
                                col().gap(px(2.)).children(
                                    info.notes_blocks
                                        .iter()
                                        .enumerate()
                                        .map(|(i, b)| b.render_compact(i, 12., p, cx)),
                                ),
                            ),
                    )
            })
            .child(row().pt(px(2.)).child(link_text_button(
                "about-remind-later",
                self.t("稍后提醒", "Remind Me Later"),
                p.muted,
                |ui, cx| ui.reset_app_update(cx),
                cx,
            )))
    }

    fn about_resource_card(
        id: &'static str,
        glyph: gpui::AnyElement,
        copy: (&'static str, &'static str, &'static str),
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let (title, description, url) = copy;
        let subsurface = about_subsurface(p);
        row()
            .id(id)
            .items_start()
            .gap(px(12.))
            .min_w_0()
            .flex_1()
            .px(px(14.))
            .py(px(13.))
            .rounded(px(10.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.settings_border()))
            .shadow(p.settings_card_shadow())
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(p.hover)).border_color(rgb(p.line)))
            .active(move |s| s.bg(rgb(p.pressed)))
            .tooltip(p.tip(url))
            .child(
                row()
                    .size(px(28.))
                    .mt(px(1.))
                    .flex_none()
                    .justify_center()
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(p.settings_divider()))
                    .bg(rgb(subsurface))
                    .child(glyph),
            )
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(3.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                text(title, 13., p.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(icon(EXTERNAL, 14., p.muted)),
                    )
                    .child(text(description, 12., p.sub).line_height(gpui::rems(20. / 16.))),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url)))
    }

    fn about_resources_section(&self, width: Pixels, p: Theme, cx: &Context<Self>) -> Div {
        let inner = (f32::from(width) - 2. * self.preferences.gutter).max(0.);
        let repo = Self::about_resource_card(
            "about-repo-link",
            icon("Github", 16., p.sub).into_any_element(),
            (
                self.t("Git 开源地址", "Git Repository"),
                self.t(
                    "查看源码、提交 Issue 或参与 Pull Request。",
                    "View source code, submit issues, or contribute pull requests.",
                ),
                REPOSITORY_URL,
            ),
            p,
            cx,
        );
        let manual = Self::about_resource_card(
            "about-manual-link",
            p.symbol(symbols::BOOK, 16.).into_any_element(),
            (
                self.t("操作手册", "User Manual"),
                self.t(
                    "查看功能清单、使用说明和能力边界。",
                    "View feature list, usage notes, and capability boundaries.",
                ),
                MANUAL_URL,
            ),
            p,
            cx,
        );
        let grid = if inner >= 520. {
            row().items_stretch().gap(px(10.)).child(repo).child(manual)
        } else {
            col().gap(px(10.)).child(repo).child(manual)
        };
        col()
            .flex_none()
            .gap(px(7.))
            .child(section_header(
                self.t("项目资源", "Project Resources"),
                p,
                None,
            ))
            .child(grid)
    }

    fn about_author_section(&self, p: Theme, cx: &Context<Self>) -> Div {
        let subsurface = about_subsurface(p);
        let card = p.settings_card().px(px(16.)).py(px(14.)).child(
            row()
                .items_start()
                .gap(px(12.))
                .child(
                    row()
                        .size(px(28.))
                        .mt(px(1.))
                        .flex_none()
                        .justify_center()
                        .rounded(px(7.))
                        .border_1()
                        .border_color(rgb(p.settings_divider()))
                        .bg(rgb(subsurface))
                        .child(icon("UserRound", 16., p.sub)),
                )
                .child(
                    col()
                        .min_w_0()
                        .flex_1()
                        .gap(px(6.))
                        .child(
                            row()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(
                                    text("hxx / dark-hxx", 13., p.text)
                                        .font_weight(FontWeight::MEDIUM),
                                )
                                .child(
                                    p.button("about-author-profile", "")
                                        .h(px(28.))
                                        .px(px(10.))
                                        .rounded(px(7.))
                                        .bg(rgb(p.panel))
                                        .border_color(rgb(p.line))
                                        .child(icon("Github", 13., p.text))
                                        .child(
                                            text(
                                                self.t("查看作者主页", "View Author Profile"),
                                                12.,
                                                p.text,
                                            )
                                            .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(icon(EXTERNAL, 12., p.muted))
                                        .tooltip(p.tip(AUTHOR_URL))
                                        .on_click(cx.listener(|_, _, _, cx| {
                                            cx.open_url(AUTHOR_URL);
                                        })),
                                ),
                        )
                        .child(
                            text(
                                self.t(
                                    "项目长期围绕 AI CLI 工作流、终端体验、历史会话分析和多项目管理持续演进。",
                                    "The project continues to evolve around AI CLI workflows, terminal experience, history analytics, and multi-project management.",
                                ),
                                12.,
                                p.sub,
                            )
                            .line_height(gpui::rems(20. / 16.)),
                        ),
                ),
        );
        col()
            .flex_none()
            .gap(px(7.))
            .child(section_header(self.t("作者信息", "Author"), p, None))
            .child(card)
    }

    pub(super) fn about_settings(&self, p: Theme, width: Pixels, cx: &Context<Self>) -> Div {
        let heading = self.settings_heading(
            self.t("关于 CLI-Manager", "About CLI-Manager"),
            self.t(
                "查看应用更新、项目介绍、开源地址、操作手册与作者信息。",
                "View app updates, project information, repository links, manuals, and author details.",
            ),
            p,
            cx,
        );
        col()
            .relative()
            .flex_1()
            .min_h_0()
            .child(heading)
            .child(
                col()
                    .id("about-scroll")
                    .track_scroll(&self.preferences.about.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(self.settings_gutter())
                    .pt(px(20.))
                    .pb(px(44.))
                    .gap(px(20.))
                    .child(self.about_hero_card(p))
                    .child(self.about_updates_section(p, cx))
                    .child(self.about_resources_section(width, p, cx))
                    .child(self.about_author_section(p, cx)),
            )
            .child(scroll_hint(&self.preferences.about.scroll, p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_and_detects_newer_releases() {
        let current = parse_semver("1.5.4").unwrap();
        assert_eq!(parse_semver("V1.5.5"), Some(semver::Version::new(1, 5, 5)));
        assert_eq!(
            parse_semver(" v1.5.5 "),
            Some(semver::Version::new(1, 5, 5))
        );
        assert_eq!(parse_semver("vv1.5.5"), None);
        assert_eq!(parse_semver("invalid"), None);

        let newer = parse_tauri_manifest(
            br#"{"version":"v1.5.5","pub_date":"2026-12-24T00:00:00Z","notes":"- Added feature\n- [link](https://example.org)"}"#,
        )
        .unwrap();
        let info = evaluate_release(&current, newer).unwrap();
        assert_eq!(info.version, "1.5.5");
        assert_eq!(
            info.release_url,
            "https://github.com/dark-hxx/CLI-Manager/releases/tag/V1.5.5"
        );
        assert_eq!(info.notes_blocks.len(), 2);

        let same = parse_tauri_manifest(br#"{"version":"1.5.4"}"#).unwrap();
        assert!(evaluate_release(&current, same).is_none());

        let older = parse_tauri_manifest(br#"{"version":"1.5.3"}"#).unwrap();
        assert!(evaluate_release(&current, older).is_none());
    }

    #[test]
    fn github_release_rejects_drafts_and_untrusted_release_urls() {
        assert!(parse_github_release(br#"{"tag_name":"V1.5.5","draft":true}"#).is_err());
        let untrusted = parse_github_release(
            br#"{"tag_name":"V1.5.5","html_url":"https://evil.example/dark-hxx/CLI-Manager/releases/tag/V1.5.5"}"#,
        )
        .unwrap();
        assert_eq!(
            untrusted.release_url,
            "https://github.com/dark-hxx/CLI-Manager/releases/tag/V1.5.5"
        );
        let trusted = parse_github_release(
            br#"{"tag_name":"v1.5.5","html_url":"https://github.com/dark-hxx/CLI-Manager/releases/tag/v1.5.5"}"#,
        )
        .unwrap();
        assert_eq!(
            trusted.release_url,
            "https://github.com/dark-hxx/CLI-Manager/releases/tag/v1.5.5"
        );
    }

    #[test]
    fn fallback_and_error_classification_behave_as_expected() {
        let current = parse_semver("1.5.4").unwrap();
        let mut calls = Vec::new();
        let found = resolve_update_with(&current, &|| true, |url| {
            calls.push(url.to_owned());
            Ok(br#"{"version":"1.5.6","notes":"Hello"}"#.to_vec())
        })
        .unwrap()
        .unwrap();
        assert_eq!(calls, [RELEASE_MANIFEST_URL]);
        assert_eq!(found.version, "1.5.6");

        calls.clear();
        let fallback = resolve_update_with(&current, &|| true, |url| {
            calls.push(url.to_owned());
            if url == RELEASE_MANIFEST_URL {
                Err(FetchFailure::HttpStatus(404))
            } else {
                Ok(
                    br#"{"tag_name":"V1.5.7","published_at":"2026-12-25T10:00:00Z","body":"Fix"}"#
                        .to_vec(),
                )
            }
        })
        .unwrap()
        .unwrap();
        assert_eq!(calls, [RELEASE_MANIFEST_URL, GITHUB_LATEST_RELEASE_URL]);
        assert_eq!(fallback.version, "1.5.7");

        calls.clear();
        let proxy_err = resolve_update_with(&current, &|| true, |url| {
            calls.push(url.to_owned());
            Err(FetchFailure::ProxyInvalid)
        })
        .err()
        .unwrap();
        assert_eq!(calls, [RELEASE_MANIFEST_URL]);
        assert_eq!(proxy_err, ResolveFailure::Error(UpdateError::ProxyInvalid));

        let rate_limited = resolve_update_with(&current, &|| true, |url| {
            if url == RELEASE_MANIFEST_URL {
                Err(FetchFailure::HttpStatus(404))
            } else {
                Err(FetchFailure::HttpStatus(429))
            }
        })
        .err()
        .unwrap();
        assert_eq!(
            rate_limited,
            ResolveFailure::Error(UpdateError::RateLimited)
        );

        let unavailable = resolve_update_with(&current, &|| true, |_| Ok(b"not json".to_vec()))
            .err()
            .unwrap();
        assert_eq!(
            unavailable,
            ResolveFailure::Error(UpdateError::ManifestUnavailable)
        );
    }

    #[test]
    fn truncates_multibyte_release_notes_and_formats_dates() {
        let mut notes = "中🚀".repeat(650);
        notes.push_str("tail");
        let trimmed = trim_release_notes(&notes);
        assert!(trimmed.ends_with("..."));
        assert_eq!(trimmed.chars().count(), MAX_RELEASE_NOTES_CHARS + 3);

        let date = parse_release_date("2026-12-25T00:00:00Z");
        assert_eq!(
            format_date(date, "2026-12-25T00:00:00Z", Language::Chinese),
            "2026年12月25日"
        );
        assert_eq!(
            format_date(date, "2026-12-25T00:00:00Z", Language::English),
            "December 25, 2026"
        );
        let date_only = parse_release_date("2026-01-09");
        assert_eq!(
            format_date(date_only, "2026-01-09", Language::English),
            "January 9, 2026"
        );
    }
}
