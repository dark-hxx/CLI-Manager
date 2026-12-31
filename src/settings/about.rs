use crate::{
    files::markdown_blocks,
    model::Language,
    online::{RELEASE_PAGE_SIZE, RELEASE_PAGES, ReleaseFetchError, release_get, release_page},
    style::*,
    workspace::Workspace,
};
use gpui::{Context, Div, FontWeight, Pixels, div, prelude::*, px, rgb, rgba};
use serde::Deserialize;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const REPOSITORY_URL: &str = concat!("https://github.com/", env!("CLI_MANAGER_REPOSITORY"));
const MANUAL_URL: &str = concat!(
    "https://github.com/",
    env!("CLI_MANAGER_REPOSITORY"),
    "/blob/",
    env!("CLI_MANAGER_BRANCH"),
    "/docs/%E5%8A%9F%E8%83%BD%E6%B8%85%E5%8D%95.md"
);
const AUTHOR_URL: &str = concat!("https://github.com/", env!("CLI_MANAGER_AUTHOR"));
const CHANNEL: &str = env!("CLI_MANAGER_CHANNEL");
const RELEASES_URL: &str = concat!(
    "https://github.com/",
    env!("CLI_MANAGER_REPOSITORY"),
    "/releases?q=",
    env!("CLI_MANAGER_CHANNEL"),
    "-v"
);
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
                "未找到当前渠道的 GPUI 版本，请查看发布页。",
                "No matching GPUI release found. Try again later or check Releases.",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    prerelease: bool,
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

fn parse_github_release(doc: GithubRelease, channel: &str) -> Result<RawRelease, ()> {
    let preview = channel == "gpui-preview";
    let tag = doc
        .tag_name
        .strip_prefix(channel)
        .and_then(|tag| tag.strip_prefix("-v"))
        .ok_or(())?;
    let version = semver::Version::parse(tag).map_err(|_| ())?;
    if doc.draft || doc.prerelease != preview || (!preview && !version.pre.is_empty()) {
        return Err(());
    }
    // Do not follow html_url or download links supplied by the response.
    let release_url = format!("{REPOSITORY_URL}/releases/tag/{}", doc.tag_name);
    Ok(RawRelease {
        version,
        raw_date: doc.published_at.unwrap_or_default().trim().to_owned(),
        notes: doc.body.unwrap_or_default(),
        release_url,
    })
}

fn evaluate_release(current: &semver::Version, raw: RawRelease) -> Option<ReleaseInfo> {
    if !raw.version.cmp_precedence(current).is_gt() {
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
    let missing = ResolveFailure::Error(UpdateError::ManifestUnavailable);
    let mut newest: Option<RawRelease> = None;
    for page in 1..=RELEASE_PAGES {
        if !current_flag() {
            return Err(ResolveFailure::Cancelled);
        }
        let response = fetch(&release_page(page));
        if !current_flag() {
            return Err(ResolveFailure::Cancelled);
        }
        let bytes = match response {
            Ok(bytes) => bytes,
            Err(failure) => {
                return Err(ResolveFailure::Error(
                    map_fetch_failure(failure).map_err(|()| ResolveFailure::Cancelled)?,
                ));
            }
        };
        let docs: Vec<GithubRelease> = serde_json::from_slice(&bytes).map_err(|_| missing)?;
        let count = docs.len();
        for doc in docs {
            if let Ok(raw) = parse_github_release(doc, CHANNEL)
                && newest
                    .as_ref()
                    .is_none_or(|old| raw.version.cmp_precedence(&old.version).is_gt())
            {
                newest = Some(raw);
            }
        }
        if count < RELEASE_PAGE_SIZE {
            break;
        }
    }
    newest
        .map(|raw| evaluate_release(current, raw))
        .ok_or(missing)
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
                            |_, cx| cx.open_url(RELEASES_URL),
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
                if CHANNEL == "gpui-preview" {
                    self.t("GPUI 预览版更新", "GPUI Preview Updates")
                } else {
                    self.t("GPUI 正式版更新", "GPUI Stable Updates")
                },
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
                                    text(env!("CLI_MANAGER_AUTHOR"), 13., p.text)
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

        let parse = |tag: &str| {
            parse_github_release(serde_json::from_value(serde_json::json!({
            "tag_name":tag, "published_at":"2026-12-24T00:00:00Z","body":"- Added feature\n- [link](https://example.org)", "html_url":"https://evil.example"
        })).unwrap(),"gpui").unwrap()
        };
        let info = evaluate_release(&current, parse("gpui-v1.5.5")).unwrap();
        assert_eq!(info.version, "1.5.5");
        assert_eq!(
            info.release_url,
            format!("{REPOSITORY_URL}/releases/tag/gpui-v1.5.5")
        );
        assert_eq!(info.notes_blocks.len(), 2);
        assert!(evaluate_release(&current, parse("gpui-v1.5.4")).is_none());
        assert!(evaluate_release(&current, parse("gpui-v1.5.3")).is_none());
    }

    #[test]
    fn channels_are_disjoint_and_no_release_is_not_up_to_date() {
        for (tag, draft, pre, stable, preview) in [
            ("v90.0.0", false, false, false, false),
            ("gpui-v2.0.0", true, false, false, false),
            ("gpui-v2.0.0", false, true, false, false),
            ("gpui-v2.0.0-beta", false, false, false, false),
            ("gpui-v2.0.0", false, false, true, false),
            ("gpui-preview-v2.0.0-beta", false, true, false, true),
            ("gpui-preview-v2.0.0", false, false, false, false),
            ("gpui-v2.0.0/other", false, false, false, false),
        ] {
            for (channel, expected) in [("gpui", stable), ("gpui-preview", preview)] {
                let doc = serde_json::from_value(
                    serde_json::json!({"tag_name":tag, "draft":draft, "prerelease":pre}),
                )
                .unwrap();
                assert_eq!(
                    parse_github_release(doc, channel).is_ok(),
                    expected,
                    "{tag}"
                );
            }
        }
        assert_eq!(
            resolve_update_with(&semver::Version::new(1, 0, 0), &|| true, |_| Ok(
                br#"[{"tag_name":"v90.0.0"}]"#.to_vec()
            ))
            .err(),
            Some(ResolveFailure::Error(UpdateError::ManifestUnavailable))
        );
    }

    #[test]
    fn desktop_release_selects_newest_on_matching_channel() {
        let current = parse_semver("1.5.4").unwrap();
        let mut calls = Vec::new();
        let found = resolve_update_with(&current, &|| true, |url| {
            calls.push(url.to_owned());
            if calls.len() == 1 {return Ok(serde_json::to_vec(&vec![serde_json::json!({"tag_name":"v90.0.0"});RELEASE_PAGE_SIZE]).unwrap());}
            let releases = ["1.5.5","1.5.7","1.5.6"].map(|v| serde_json::json!({"tag_name":format!("{CHANNEL}-v{v}"),"prerelease":CHANNEL=="gpui-preview"}));
            Ok(serde_json::to_vec(&releases).unwrap())
        }).unwrap().unwrap();
        assert_eq!(calls, [release_page(1), release_page(2)]);
        assert_eq!(found.version, "1.5.7");
        for (failure, expected) in [
            (FetchFailure::ProxyInvalid, UpdateError::ProxyInvalid),
            (
                FetchFailure::HttpStatus(404),
                UpdateError::ManifestUnavailable,
            ),
            (FetchFailure::HttpStatus(429), UpdateError::RateLimited),
            (FetchFailure::Network, UpdateError::Network),
        ] {
            let result = resolve_update_with(&current, &|| true, |_| Err(failure));
            assert_eq!(result.err(), Some(ResolveFailure::Error(expected)));
        }
        assert_eq!(
            resolve_update_with(&current, &|| false, |_| panic!()).err(),
            Some(ResolveFailure::Cancelled)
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
