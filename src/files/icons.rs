use gpui::{FontWeight, prelude::*, px, rgb, rgba};

use super::Entry;
use crate::{
    style::{Theme, row},
    workspace::Workspace,
};

pub(super) fn entry_icon(entry: &Entry) -> gpui::Img {
    if entry.folder {
        let name = entry.name.rsplit('/').next().unwrap_or(&entry.name);
        crate::artwork::folder(name, entry.expanded, 16.)
    } else {
        crate::artwork::file(&entry.name, 16.)
    }
}

fn git_label(mark: &'static str) -> (&'static str, &'static str, &'static str) {
    match mark {
        "*" => ("*", "编辑中", "Editing"),
        "?" => ("U", "未跟踪", "Untracked"),
        "U" => ("C", "合并冲突", "Merge conflict"),
        "A" => ("A", "新增", "Added"),
        "D" => ("D", "删除", "Deleted"),
        "T" => ("T", "文件类型更改", "Type changed"),
        _ => ("M", "有更改", "Modified"),
    }
}

pub(super) fn git_color(mark: &str, p: Theme) -> u32 {
    match mark {
        "*" => 0x7dcfff,
        "?" => p.sub,
        "A" => p.green,
        "D" | "U" => p.red,
        _ => p.blue,
    }
}

pub(crate) fn git_badge(mark: &'static str, ui: &Workspace, p: Theme) -> impl IntoElement + use<> {
    let (label, zh, en) = git_label(mark);
    let color = git_color(mark, p);
    row()
        .id("file-git-mark")
        .size(px(16.))
        .flex_none()
        .justify_center()
        .rounded(px(4.))
        .bg(rgba((color << 8) | 0x20))
        .font_family(crate::platform::CODE_FONT)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.2))
        .text_color(rgb(color))
        .tooltip(p.tip(ui.t(zh, en)))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untracked_badge_is_not_a_merge_conflict() {
        assert_eq!(git_label("?"), ("U", "未跟踪", "Untracked"));
        assert_eq!(git_label("U"), ("C", "合并冲突", "Merge conflict"));
    }
}
