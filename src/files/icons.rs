use gpui::{Div, FontWeight, div, prelude::*, px, rgb, rgba};

use super::Entry;
use crate::{
    style::{CHECK, CODE, FILE, GEAR, HISTORY, TERMINAL, Theme, filled_icon, icon, row},
    workspace::Workspace,
};

const FOLDER: &str = "M2 6q0-2 2-2h5l3 3h8q2 0 2 2v9q0 2-2 2H4q-2 0-2-2z";
const OPEN: &str = "M2 16V5h7l3 2h8v1H5z M3 20l4-9h16l-4 9z";
const LAYERS: &str = "M7 4h14v12H7z M3 8v12h14 M10 8h8 M10 12h5";
const SCROLL: &str = "M6 19V6q0-3 3-3h10q3 0 3 4h-4v11q0 3-3 3H5q-3 0-3-4h10q0 4 3 4";
const IMAGE: &str = "M2 4h20v16H2z M2 17l6-7 6 6 3-3 5 5 M17 8h1";
const JSON: &str =
    "M9 3Q6 3 6 6v3q0 3-4 3 4 0 4 3v3q0 3 3 3 M15 3q3 0 3 3v3q0 3 4 3-4 0-4 3v3q0 3-3 3";
const MARKDOWN: &str = "M3 17V8l4 4 4-4v9h-1v-6l-3 3-3-3v6z M18 7h1v6h3l-3.5 4-3.5-4h3z";
const GIT: &str = "M12 2l10 10-10 10L2 12z";
const GIT_LINES: &str =
    "M8 4l8 8 M11 7v9 M12 16a1 1 0 1 1-2 0 1 1 0 1 1 2 0 M17 12a1 1 0 1 1-2 0 1 1 0 1 1 2 0";
const INFO: &str = "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0";
const LOCK: &str = "M5 10h14v11H5z M8 10V7a4 4 0 0 1 8 0v3h-1V7a3 3 0 0 0-6 0v3z";
const RUST: &str = "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M7 8h7a2 2 0 0 1 0 4H9v-4 M7 16h5 M9 12v4 M14 12l2 4h1 M12 2v2 M12 20v2 M2 12h2 M20 12h2 M5 5l1 1 M18 18l1 1 M5 19l1-1 M18 6l1-1";

fn folder_style(name: &str) -> (u32, Option<&'static str>) {
    match name {
        "src" | "source" | "lib" | "crates" => (0x42a84c, Some(CODE)),
        "assets" | "resources" | "static" => (0xeeb41c, Some(LAYERS)),
        "docs" | "doc" => (0x0081b8, Some(FILE)),
        "scripts" | "bin" => (0x597987, Some(SCROLL)),
        "test" | "tests" | "__tests__" => (0x239877, Some(CHECK)),
        "img" | "images" | "icons" => (0x9571db, Some(IMAGE)),
        "config" | ".config" | ".cargo" => (0x426db5, Some(GEAR)),
        "target" | "dist" | "build" | "node_modules" => (0x235788, None),
        _ => (0x1e90ff, None),
    }
}

fn file_style(name: &str, light: bool, p: Theme) -> (&'static str, u32) {
    let blue = if light { 0x1376ae } else { 0x42adf5 };
    let gold = if light { 0x956309 } else { 0xffd343 };
    let orange = if light { 0xc04413 } else { 0xfa733e };
    let green = if light { 0x487d0c } else { 0x91cd34 };
    match name {
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitconfig" => (GIT, 0xed501b),
        "readme" | "readme.md" | "readme.txt" | "readme.rst" => (INFO, blue),
        "changelog" | "changelog.md" | "changes.md" => (HISTORY, green),
        "package-lock.json" | "pnpm-lock.yaml" => (LOCK, gold),
        _ => match name.rsplit_once('.').map(|(_, ext)| ext) {
            Some("lock") => (LOCK, gold),
            Some("md" | "mdx" | "markdown") => (MARKDOWN, blue),
            Some("rs") => (RUST, orange),
            Some("toml" | "ini" | "cfg" | "conf" | "env") => (GEAR, blue),
            Some("json" | "jsonc" | "jsonl" | "yaml" | "yml") => (JSON, gold),
            Some("sh" | "zsh" | "bash" | "bat" | "cmd") => (TERMINAL, green),
            Some("ps1" | "psm1") => (TERMINAL, blue),
            Some("js" | "jsx" | "mjs" | "cjs") => (CODE, gold),
            Some("ts" | "tsx" | "py" | "go" | "c" | "cpp" | "h" | "css") => (CODE, blue),
            Some("html" | "xml" | "java" | "kt") => (CODE, orange),
            Some("svg" | "jpg" | "jpeg" | "png" | "webp" | "gif" | "ico") => (IMAGE, 0xa076df),
            _ => (FILE, p.muted),
        },
    }
}

pub(super) fn entry_icon(entry: &Entry, light: bool, p: Theme) -> Div {
    let name = entry.name.to_ascii_lowercase();
    let base = div().size(px(16.)).relative().flex_none();
    if entry.folder {
        let (tint, symbol) = folder_style(&name);
        let path = if entry.expanded { OPEN } else { FOLDER };
        return base
            .child(filled_icon(path, 16., tint))
            .when_some(symbol, |d, path| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .right(px(-1.))
                        .child(icon(path, 11., 0xffffff)),
                )
            });
    }
    let (path, color) = file_style(&name, light, p);
    let detail = match path {
        GIT => Some(GIT_LINES),
        INFO => Some("M12 11v6 M12 7v.5"),
        LOCK => Some("M12 14v2"),
        GEAR => Some("M14 12a2 2 0 1 1-4 0 2 2 0 1 1 4 0"),
        _ => None,
    };
    if detail.is_none() && path != MARKDOWN {
        return base.child(icon(path, 16., color));
    }
    base.child(filled_icon(path, 16., color))
        .when_some(detail, |d, line| {
            d.child(div().absolute().inset_0().child(icon(line, 16., p.bg)))
        })
}

fn git_label(mark: &'static str) -> (&'static str, &'static str, &'static str) {
    match mark {
        "?" => ("U", "未跟踪", "Untracked"),
        "U" => ("!", "合并冲突", "Merge conflict"),
        "A" => ("A", "新增", "Added"),
        "D" => ("D", "删除", "Deleted"),
        "T" => ("T", "文件类型更改", "Type changed"),
        _ => ("M", "有更改", "Modified"),
    }
}

pub(super) fn git_badge(mark: &'static str, ui: &Workspace, p: Theme) -> impl IntoElement + use<> {
    let (label, zh, en) = git_label(mark);
    let color = match mark {
        "?" => p.sub,
        "A" => p.green,
        "D" | "U" => p.red,
        _ => p.blue,
    };
    row()
        .id("file-git-mark")
        .size(px(16.))
        .flex_none()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(rgba((color << 8) | 0x72))
        .bg(rgba((color << 8) | 0x12))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(10.))
        .text_color(rgb(color))
        .tooltip(p.tip(ui.t(zh, en)))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_project_files_take_precedence_over_extensions() {
        for light in [false, true] {
            let glyph = |name| file_style(name, light, Theme::new(light)).0;
            assert_eq!(glyph("readme.md"), INFO);
            assert_eq!(glyph("changelog.md"), HISTORY);
            assert_eq!(glyph("agents.md"), MARKDOWN);
            assert_eq!(glyph("build.rs"), RUST);
            assert_eq!(glyph("cargo.toml"), GEAR);
            assert_eq!(glyph("package-lock.json"), LOCK);
            assert_eq!(glyph("cargo.lock"), LOCK);
            assert_eq!(glyph(".gitignore"), GIT);
            assert_eq!(glyph("other"), FILE);
        }
        assert_eq!(folder_style("src").1, Some(CODE));
        assert_ne!(folder_style("docs"), folder_style("assets"));
        assert_eq!(folder_style("other").1, None);
    }

    #[test]
    fn untracked_badge_is_not_a_merge_conflict() {
        assert_eq!(git_label("?"), ("U", "未跟踪", "Untracked"));
        assert_eq!(git_label("U"), ("!", "合并冲突", "Merge conflict"));
    }
}
