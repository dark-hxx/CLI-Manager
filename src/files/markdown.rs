use super::{
    editor::Draft,
    markdown_blocks::{Block, link_at, parse},
    *,
};
use gpui::{Keystroke, ListAlignment, ListOffset, ListState, ScrollStrategy, canvas, list};
use percent_encoding::percent_decode_str;

pub(super) fn supported(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "md" | "markdown" | "mdown" | "mkd"
        )
    })
}

pub(super) struct Preview {
    scroll: ListState,
    blocks: Vec<Block>,
}

impl Preview {
    pub(super) fn reload(&mut self, source: &str) {
        let offset = self.scroll.logical_scroll_top();
        self.blocks = parse(source);
        self.scroll.reset(self.blocks.len());
        if !self.blocks.is_empty() {
            self.scroll.scroll_to(ListOffset {
                item_ix: offset.item_ix.min(self.blocks.len() - 1),
                ..offset
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Destination {
    preview: bool,
    fragment: String,
    line: Option<usize>,
}

impl Destination {
    pub(super) fn line(line: usize) -> Self {
        Self {
            line: Some(line),
            ..Default::default()
        }
    }
}

#[derive(Debug, PartialEq)]
enum Target {
    External(url::Url),
    Local(PathBuf, String),
}

fn decode(s: &str) -> Option<String> {
    for (i, _) in s.match_indices('%') {
        if !s
            .as_bytes()
            .get(i + 1..i + 3)?
            .iter()
            .all(u8::is_ascii_hexdigit)
        {
            return None;
        }
    }
    let decoded = percent_decode_str(s).decode_utf8().ok()?;
    (!decoded.contains(char::is_control)).then(|| decoded.into_owned())
}

fn resolve_link(current: &Path, href: &str) -> Option<Target> {
    let href = href.trim();
    if href.is_empty() || href.contains(char::is_control) {
        return None;
    }
    if let Ok(url) = url::Url::parse(href) {
        return matches!(url.scheme(), "http" | "https" | "mailto")
            .then_some(Target::External(url));
    }
    let (path, fragment) = href.split_once('#').unwrap_or((href, ""));
    let fragment = decode(fragment)?;
    if path.is_empty() {
        return Some(Target::Local(current.into(), fragment));
    }
    let path = decode(path)?.replace('\\', "/");
    if path.starts_with("//") || path.contains(['?', ':']) {
        return None;
    }
    let mut target = if path.starts_with('/') {
        PathBuf::new()
    } else {
        current.parent()?.to_owned()
    };
    for segment in path.split('/') {
        match segment {
            "." | "" => {}
            ".." => {
                if !target.pop() {
                    return None;
                }
            }
            part if allowed_name(part.as_ref()) => target.push(part),
            _ => return None,
        }
    }
    (!target.as_os_str().is_empty()).then_some(Target::Local(target, fragment))
}

impl Workspace {
    pub(super) fn markdown_modes(&self, p: Theme, cx: &Context<Self>) -> Div {
        let preview = self.files.preview.is_some();
        row()
            .flex_none()
            .rounded_md()
            .bg(rgb(p.rail))
            .p(px(2.))
            .children([false, true].map(|on| {
                let label = if on {
                    self.t("预览", "Preview")
                } else {
                    self.t("源码", "Source")
                };
                row()
                    .id(("markdown-mode", on as usize))
                    .px(px(6.))
                    .h(px(22.))
                    .cursor_pointer()
                    .rounded_md()
                    .when(on == preview, |el| el.bg(rgb(p.bg)))
                    .when(on != preview, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                    .child(text(
                        label,
                        11.,
                        if on == preview { p.accent } else { p.sub },
                    ))
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.reset_input();
                        ui.files.typing = true;
                        if on != ui.files.preview.is_some() {
                            ui.apply_destination(
                                Some(Destination {
                                    preview: on,
                                    ..Default::default()
                                }),
                                cx,
                            );
                        }
                        cx.notify();
                    }))
            }))
    }

    pub(super) fn markdown_panel(
        &self,
        preview: &Preview,
        d: &Draft,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let size = f32::from(
            self.files
                .zoom
                .unwrap_or(self.prefs.appearance.general.size)
                .clamp(8, 32),
        );
        let view = cx.entity();
        let wheel = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                Self::register_document_zoom(view, bounds, window);
            },
        )
        .absolute()
        .size_full();
        col()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when_some(d.error, |el, e| {
                el.child(text(e.message(self), 12., p.red).p(px(8.)))
            })
            .when(preview.blocks.is_empty(), |el| {
                el.child(
                    text(
                        self.t("没有可预览的内容", "Nothing to preview"),
                        13.,
                        p.muted,
                    )
                    .p(px(16.)),
                )
            })
            .child(
                list(
                    preview.scroll.clone(),
                    cx.processor(move |ui, index: usize, _, cx| {
                        let Some(block) =
                            ui.files.preview.as_ref().and_then(|v| v.blocks.get(index))
                        else {
                            return gpui::div().into_any_element();
                        };
                        block.render(index, size, p, cx).into_any_element()
                    }),
                )
                .flex_1()
                .min_h_0()
                .w_full()
                .pb(px(16.)),
            )
            .child(wheel)
    }

    pub(super) fn source_link(&mut self, at: usize, cx: &mut Context<Self>) {
        if !self
            .files
            .active_draft
            .as_ref()
            .is_some_and(|k| supported(&k.path))
        {
            return;
        }
        let Some(d) = self.files.current_draft() else {
            return;
        };
        let start = d.buffer.lines[0].start;
        if let Some(href) = link_at(&d.buffer.text[start..], at.saturating_sub(start)) {
            self.follow_markdown_link(&href, false, cx);
        }
    }

    pub(super) fn follow_markdown_link(
        &mut self,
        href: &str,
        preview: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.files.active_draft.as_ref() else {
            return;
        };
        match resolve_link(&key.path, href) {
            Some(Target::External(url)) => cx.open_url(url.as_str()),
            Some(Target::Local(path, fragment)) => {
                self.open_target(
                    path,
                    Some(Destination {
                        preview,
                        fragment,
                        line: None,
                    }),
                    cx,
                );
            }
            None => self.show(
                self.t(
                    "链接无效、协议不支持或路径超出项目范围",
                    "Invalid, unsupported or out-of-project link",
                ),
                cx,
            ),
        }
    }

    pub(super) fn apply_destination(
        &mut self,
        target: Option<Destination>,
        cx: &mut Context<Self>,
    ) {
        let Some(destination) = target else {
            return;
        };
        let Destination {
            preview,
            fragment,
            line,
        } = destination;
        if let Some(line) = line {
            self.files.preview = None;
            if let Some(d) = self.files.draft_mut() {
                let row = line.clamp(1, d.buffer.lines.len()) - 1;
                let at = d.buffer.lines[row].start;
                d.search.blur();
                d.preferred_column = None;
                d.buffer.jump(at, false);
                if d.layout.stale(d.buffer.revision) {
                    // 首次打开时折行布局尚未生成，交给下一次布局定位。
                    d.restore_top = Some(at);
                } else {
                    d.restore_top = None;
                    d.scroll
                        .scroll_to_item_strict(d.layout.at(at), ScrollStrategy::Center);
                }
            }
            cx.notify();
            return;
        }
        let markdown = self
            .files
            .active_draft
            .as_ref()
            .is_some_and(|k| supported(&k.path))
            && self.files.current_draft().is_some();
        if !markdown {
            if !fragment.is_empty() {
                self.missing_heading(cx);
            }
            return;
        }
        if !preview && fragment.is_empty() && self.files.preview.take().is_some() {
            // Switching views must preserve the exact editor selection and scroll.
            cx.notify();
            return;
        }
        let Some(d) = self.files.current_draft() else {
            return;
        };
        let start = d.buffer.lines[0].start;
        let blocks = parse(&d.buffer.text[start..]);
        let anchor = if fragment.is_empty() {
            Some((0, 0))
        } else {
            blocks.iter().enumerate().find_map(|(i, b)| {
                let (id, at) = b.heading.as_ref()?;
                (id == &fragment).then_some((i, *at))
            })
        };
        if preview {
            let scroll = ListState::new(blocks.len(), ListAlignment::Top, px(100.));
            if let Some((index, _)) = anchor {
                scroll.scroll_to(ListOffset {
                    item_ix: index,
                    offset_in_item: px(0.),
                });
            }
            self.files.preview = Some(Preview { scroll, blocks });
        } else {
            self.files.preview = None;
            if let Some((_, at)) = anchor
                && let Some(d) = self.files.draft_mut()
            {
                d.search.blur();
                d.preferred_column = None;
                d.restore_top = None;
                d.buffer.jump(start + at, false);
                d.scroll
                    .scroll_to_item_strict(d.layout.at(start + at), ScrollStrategy::Center);
            }
        }
        if anchor.is_none() {
            self.missing_heading(cx);
        }
        cx.notify();
    }

    fn missing_heading(&mut self, cx: &mut Context<Self>) {
        self.show(
            self.t("未找到 Markdown 标题", "Markdown heading not found"),
            cx,
        );
    }

    pub(super) fn preview_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = key.modifiers;
        let name = key.key.as_str();
        match name {
            "tab" if m.control => self.cycle(m.shift, cx),
            "w" if m.control && !m.shift => {
                if let Some(k) = self.files.active_draft.clone() {
                    self.request_close_documents(vec![k], cx);
                }
            }
            "s" if m.control => self.save_file_text(cx),
            "f" if m.alt && self.in_files() => self.begin_file_action(Action::Search, cx),
            _ if self.files.preview.is_some() => {
                if m.control && matches!(name, "=" | "+" | "-" | "0") {
                    self.zoom_document(
                        match name {
                            "0" => 0,
                            "-" => -1,
                            _ => 1,
                        },
                        cx,
                    );
                } else if m.control && matches!(name, "f" | "h") {
                    self.files.preview = None;
                    self.open_document_search(name == "h", cx);
                } else if let Some(v) = &self.files.preview {
                    match name {
                        "home" => v.scroll.scroll_to(ListOffset {
                            item_ix: 0,
                            offset_in_item: px(0.),
                        }),
                        "end" => v.scroll.scroll_to_end(),
                        "down" | "up" | "pagedown" | "pageup" => {
                            let step = if name.starts_with("page") {
                                v.scroll.viewport_bounds().size.height
                            } else {
                                px(36.)
                            };
                            v.scroll
                                .scroll_by(if name.ends_with("up") { -step } else { step });
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        cx.notify();
        true
    }
}

#[test]
fn local_navigation_rejects_escaping_and_invalid_links() {
    assert!(supported(Path::new("docs/说明.MDOWN")));
    assert!(!supported(Path::new("docs/说明.md.exe")));
    let path = Path::new("docs/readme.md");
    assert_eq!(
        resolve_link(path, "../other%20file.md#%E4%B8%AD"),
        Some(Target::Local("other file.md".into(), "中".into()))
    );
    assert_eq!(
        resolve_link(path, "#section"),
        Some(Target::Local(path.to_owned(), "section".into()))
    );
    assert_eq!(
        resolve_link(path, "/a.md"),
        Some(Target::Local("a.md".into(), String::new()))
    );
    for link in [
        "../%2e%2e/private",
        "file:///C:/private",
        "//server/path",
        "%5c%5cserver",
        "C:%5cWindows",
        "javascript:alert(1)",
        "bad%2",
        "%00",
        "bad?q=1",
        "/.git/config",
    ] {
        assert_eq!(resolve_link(path, link), None, "{link}");
    }
    assert!(matches!(
        resolve_link(path, "https://example.org"),
        Some(Target::External(_))
    ));
}
