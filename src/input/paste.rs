//! 终端粘贴必须先区分附件与文字。ClipboardItem::text 还会把多个文件路径直接拼接，不能拿它探测类型。
mod file_drop;
pub(super) mod images;
#[cfg(test)]
mod tests;

use crate::{
    keys,
    model::{Language, Tool},
    workspace::Workspace,
};
use gpui::{AppContext, ClipboardEntry, ClipboardItem, Context};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempPath;

// Windows ConPTY 将连续的粘贴帧解成字符流。Codex 的 PasteBurst 用 60 ms
// 空闲判定一次输入结束，图像检测要求每次恰好一个路径，不能用空格拼接。
const CODEX_IMAGE_INTERVAL: Duration = Duration::from_millis(180);

pub(crate) fn clipboard_image(bytes: &[u8]) -> Option<image::DynamicImage> {
    images::decode_image(bytes).ok()
}

#[derive(Default)]
pub(crate) struct PendingPaste {
    busy: bool,
    // 图片由 CLI 延后读取，不能在写入 PTY 后就删除。标签关闭或重开时释放。
    attachments: Vec<TempPath>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PasteKind {
    Normal,
    Quoted,
    Image,
}

enum Content {
    Text(String),
    Paths(Vec<PathBuf>),
    Image(Vec<u8>),
}

fn contents(item: ClipboardItem, kind: PasteKind) -> Option<Content> {
    let mut image = None;
    let mut text = String::new();
    for entry in item.into_entries() {
        match entry {
            ClipboardEntry::ExternalPaths(paths) if !paths.paths().is_empty() => {
                return Some(Content::Paths(paths.0.into_vec()));
            }
            ClipboardEntry::Image(data) if image.is_none() => image = Some(data.bytes),
            ClipboardEntry::String(s) if kind != PasteKind::Image => text.push_str(&s.text),
            _ => {}
        }
    }
    if let Some(bytes) = image {
        return Some(Content::Image(bytes));
    }
    if kind == PasteKind::Quoted {
        let trimmed = text.trim_matches(['\n', '\r']);
        text = if trimmed.contains(['\n', '\r']) {
            format!("'{trimmed}'")
        } else {
            trimmed.to_owned()
        };
    }
    (!text.is_empty()).then_some(Content::Text(text))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Issue {
    Plugin,
    Empty,
    Unavailable,
    Unsupported,
    Limit,
    Count,
    Write,
    Path,
    Remote,
    UnsupportedTool,
    Busy,
    Closed,
}

impl Issue {
    fn message(self, lang: Language) -> &'static str {
        match self {
            Self::Plugin => lang.t(
                "插件终端仅允许粘贴文字",
                "Plugin terminals only accept text pastes",
            ),
            Self::Empty => lang.t("剪贴板中没有可粘贴的图片", "No image on the clipboard"),
            Self::Unavailable => lang.t(
                "无法读取剪贴板或本地图片",
                "Cannot read the clipboard or local image",
            ),
            Self::Unsupported => lang.t("图片已损坏或格式不支持", "Invalid or unsupported image"),
            Self::Limit => lang.t(
                "图片过大，文件上限 20 MiB、4000 万像素",
                "Image too large: 20 MiB per file, 40 megapixels",
            ),
            Self::Count => lang.t(
                "仅处理前 8 张图片",
                "Only the first 8 images were processed",
            ),
            Self::Write => lang.t(
                "无法保存临时图片，请检查临时目录和磁盘空间",
                "Cannot save image. Check the temporary folder and free space.",
            ),
            Self::Path => lang.t(
                "当前终端无法安全粘贴此路径",
                "Cannot paste this path safely in this terminal",
            ),
            Self::Remote => lang.t(
                "旧版远程项目不支持拖放，未发送本地路径",
                "File drops are unavailable for legacy remote projects. No local path was sent.",
            ),
            Self::UnsupportedTool => lang.t(
                "当前 CLI 不支持图片引用",
                "Image references are not supported by this CLI",
            ),
            Self::Busy => lang.t(
                "正在处理图片，请稍后再粘贴",
                "Processing an image. Please retry shortly.",
            ),
            Self::Closed => lang.t(
                "终端尚未就绪或已退出，未粘贴",
                "Terminal not ready or closed. Nothing pasted.",
            ),
        }
    }
}

struct Destination {
    prefix: &'static str,
    shell: Tool,
    // 程序在发行版内运行时，把宿主路径换成其中可见的路径。
    place: Option<crate::wsl::Place>,
}

impl Destination {
    fn new(tool: Tool, image_only: bool) -> Result<Self, Issue> {
        let prefix = match (image_only, tool) {
            (true, Tool::Gemini | Tool::OpenCode | Tool::Kimi | Tool::Pi | Tool::Qwen) => "@",
            (true, Tool::Grok | Tool::DeepSeek | Tool::Copilot | Tool::Cline | Tool::ZCode) => {
                return Err(Issue::UnsupportedTool);
            }
            _ => "",
        };
        // 本机直启的 CLI 使用 Windows 路径；在发行版内运行的由 inside 改写。
        let shell = if tool.is_shell() || (image_only && tool == Tool::Codex) {
            tool
        } else if cfg!(target_os = "macos") {
            Tool::Sh
        } else if image_only && tool == Tool::Agy {
            // agy 1.4.9 起把粘贴的图片路径转为附件；不认 @ 前缀和 PowerShell 的 '' 转义。
            Tool::Cmd
        } else {
            Tool::PowerShell
        };
        Ok(Self {
            prefix,
            shell,
            place: None,
        })
    }

    fn inside(mut self, place: Option<crate::wsl::Place>) -> Self {
        if place.is_some() && self.shell != Tool::Codex {
            self.shell = Tool::Sh;
        }
        self.place = place;
        self
    }

    fn format(&self, paths: &[PathBuf]) -> Result<String, Issue> {
        let mut result = String::new();
        for path in paths {
            if !result.is_empty() {
                result.push(' ');
            }
            result.push_str(self.prefix);
            let inner = match &self.place {
                Some(place) => Some(place.translate(path).ok_or(Issue::Path)?),
                None => None,
            };
            let path = inner.as_deref().map_or(path.as_path(), Path::new);
            result.push_str(&quote(path, self.shell)?);
            if result.len() > 1024 * 1024 {
                return Err(Issue::Path);
            }
        }
        Ok(result)
    }
}

fn quote(path: &Path, shell: Tool) -> Result<String, Issue> {
    let raw = path.to_str().ok_or(Issue::Path)?;
    let unix = matches!(shell, Tool::Zsh | Tool::Bash | Tool::Sh | Tool::Fish);
    if raw.is_empty() || raw.chars().any(char::is_control) || (!unix && raw.contains('"')) {
        return Err(Issue::Path);
    }
    let posix = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    match shell {
        Tool::Codex => Ok(raw.to_owned()),
        Tool::Wsl => {
            let bytes = raw.as_bytes();
            if bytes.len() < 3
                || !bytes[0].is_ascii_alphabetic()
                || bytes[1] != b':'
                || !matches!(bytes[2], b'/' | b'\\')
            {
                return Err(Issue::Path);
            }
            let drive = (bytes[0] as char).to_ascii_lowercase();
            let tail = raw[3..].trim_start_matches(['/', '\\']).replace('\\', "/");
            Ok(posix(format!("/mnt/{drive}/{tail}").trim_end_matches('/')))
        }
        Tool::Cmd if raw.contains(['%', '!']) => Err(Issue::Path),
        Tool::Cmd => Ok(format!("\"{raw}\"")),
        Tool::GitBash | Tool::Zsh | Tool::Bash | Tool::Sh => Ok(posix(raw)),
        Tool::Fish => Ok(format!(
            "'{}'",
            raw.replace('\\', "\\\\").replace('\'', "\\'")
        )),
        _ => Ok(format!("'{}'", raw.replace('\'', "''"))),
    }
}

impl Workspace {
    pub(super) fn paste_target(&self) -> Option<u64> {
        if self.restoring
            || self.find.is_some()
            || self.tree_edit.is_some()
            || self.menu.is_some()
            || self.plugins.popup.is_some()
            || !self.preedit.is_empty()
        {
            return None;
        }
        self.active()
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        self.paste_clipboard(PasteKind::Normal, cx);
    }

    pub(super) fn paste_clipboard(&mut self, kind: PasteKind, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard() {
            self.paste_item(item, kind, cx);
        } else if self.paste_target().is_some() {
            self.show(Issue::Unavailable.message(self.lang()), cx);
        }
    }

    /// 把一张图片附到对话的输入框。
    pub(crate) fn paste_picture(&mut self, id: u64, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.paste_to_chat(id, Content::Image(bytes), cx);
    }

    /// 对话视图里图片和文件先作为引用留在输入框，发送时才交给 CLI。
    fn paste_to_chat(&mut self, id: u64, content: Content, cx: &mut Context<Self>) {
        if let Content::Paths(paths) = &content {
            let added = paths
                .iter()
                .filter(|path| self.chat_attach(id, path))
                .count();
            if added < paths.len() {
                self.show(Issue::Path.message(self.lang()), cx);
            }
            cx.notify();
            return;
        }
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        tab.paste.busy = true;
        let work = cx.background_spawn(async move {
            // 只用来取得落盘后的路径，引用写法由输入框决定。
            images::convert(
                content,
                &Destination {
                    prefix: "",
                    shell: Tool::Codex,
                    place: None,
                },
            )
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |ui, cx| {
                let Some(tab) = ui.tabs.iter_mut().find(|tab| tab.id == id) else {
                    return;
                };
                tab.paste.busy = false;
                match result {
                    Ok(mut batch) => {
                        let paths: Vec<_> = batch.paths.iter().map(|p| p.to_path_buf()).collect();
                        // 图片由 CLI 稍后读取，标签关闭时才清理。
                        tab.paste.attachments.append(&mut batch.paths);
                        if !paths.iter().all(|path| ui.chat_attach(id, path)) {
                            ui.show(Issue::Path.message(ui.lang()), cx);
                        }
                    }
                    Err(issue) => ui.show(issue.message(ui.lang()), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn paste_item(
        &mut self,
        item: ClipboardItem,
        kind: PasteKind,
        cx: &mut Context<Self>,
    ) {
        if self.restoring
            || self.confirm.is_some()
            || self.menu.is_some()
            || self.plugins.popup.is_some()
            || !self.preedit.is_empty()
        {
            return;
        }
        let Some(id) = self.paste_target() else {
            // 文件编辑、搜索、设置等仍由各自原有的文本输入链路接收。
            if kind != PasteKind::Image
                && let Some(text) = item.text()
            {
                self.paste_text(text, cx);
            }
            return;
        };
        let Some(tab) = self.tab(id) else { return };
        if tab.paste.busy {
            self.show(Issue::Busy.message(self.lang()), cx);
            return;
        }
        let Some(content) = contents(item, kind) else {
            self.show(Issue::Empty.message(self.lang()), cx);
            return;
        };
        if let Content::Text(text) = content {
            self.paste_text(text, cx);
            return;
        }
        if self.chat_shown(id) {
            self.paste_to_chat(id, content, cx);
            return;
        }
        if tab.is_plugin() {
            self.show(Issue::Plugin.message(self.lang()), cx);
            return;
        }
        if tab.session().is_none_or(|s| s.done()) {
            self.show(Issue::Closed.message(self.lang()), cx);
            return;
        }
        let tool = tab.tool;
        let image_only = kind == PasteKind::Image
            || matches!(content, Content::Image(_))
            || (tool == Tool::Codex
                && matches!(&content, Content::Paths(paths)
                if paths.len() == 1 && images::image_extension(&paths[0])));
        let dest = match Destination::new(tool, image_only) {
            Ok(dest) => dest.inside(tab.session().and_then(|s| s.wsl.clone())),
            Err(issue) => {
                self.show(issue.message(self.lang()), cx);
                return;
            }
        };
        if let Content::Paths(paths) = &content
            && !image_only
        {
            match dest.format(paths) {
                Ok(text) => self.paste_text(text, cx),
                Err(e) => self.show(e.message(self.lang()), cx),
            }
            return;
        }
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        tab.paste.busy = true;
        let work = cx.background_spawn(async move { images::convert(content, &dest) });
        cx.spawn(async move |this, cx| {
            let mut batch = match work.await {
                Ok(batch) => batch,
                Err(error) => {
                    let _ = this.update(cx, |ui, cx| {
                        if let Some(tab) = ui.tabs.iter_mut().find(|tab| tab.id == id) {
                            tab.paste.busy = false;
                            if ui.paste_target() == Some(id) {
                                ui.show(error.message(ui.lang()), cx);
                            }
                        }
                    });
                    return;
                }
            };
            for (i, input) in batch.inputs.iter().enumerate() {
                if i > 0 {
                    cx.background_executor().timer(CODEX_IMAGE_INTERVAL).await;
                }
                let done = i + 1 == batch.inputs.len();
                let proceed = this.update(cx, |ui, cx| {
                    let active = ui.paste_target();
                    let Some(tab) = ui.tabs.iter_mut().find(|tab| tab.id == id) else {
                        return false;
                    };
                    tab.paste.busy = false;
                    // 切换分屏、关闭、重开、进入编辑或弹窗时都不能把图片发往别的目标。
                    if active != Some(id) {
                        return false;
                    }
                    if !tab
                        .session()
                        .is_some_and(|s| s.input(keys::paste(input, s.mode())))
                    {
                        ui.show(Issue::Closed.message(ui.lang()), cx);
                        return false;
                    }
                    tab.paste.busy = !done;
                    if done {
                        tab.paste.attachments.append(&mut batch.paths);
                    } else {
                        tab.paste.attachments.push(batch.paths.remove(0));
                    }
                    if done && let Some(warning) = batch.warning {
                        ui.show(warning.message(ui.lang()), cx);
                    }
                    cx.notify();
                    true
                });
                if !matches!(proceed, Ok(true)) {
                    return;
                }
            }
        })
        .detach();
    }
}
