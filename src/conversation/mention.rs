//! 输入框里打「@」时弹出的清单：列出项目里的文件与文件夹，选中的收成小胶囊。
//!
//! 只记路径，不读内容；忽略规则与文件树相同。读取与筛选都在后台线程，清单随对话视图释放。
use super::{View, composer::Composer};
use crate::{
    files::{allowed_name, ignore::Rules},
    settings::mix,
    style::*,
    workspace::Workspace,
};
use gpui::{AnyElement, AppContext, Context, ScrollHandle, div, prelude::*, px, relative, rgb};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// 最多记这么多条路径，约占 6 MB。
const MAX: usize = 100_000;
const SHOWN: usize = 50;
const BATCH: usize = 256;
const DEPTH: usize = 40;
const ROW: f32 = 28.;
/// 刚读过不久就不重读。
const FRESH: Duration = Duration::from_secs(5);
/// 还没读完时，隔这么久把新读到的也筛进来。
const STEP: Duration = Duration::from_millis(120);
const WAIT: Duration = Duration::from_millis(1500);

/// 路径首尾相接存成一整段，用「/」分隔；文件夹以「/」结尾。
#[derive(Default)]
struct List {
    text: String,
    ends: Vec<u32>,
}

/// 次序：先比档次，再比层级与长短，最后按名称。
type Rank<'a> = (u8, usize, usize, &'a str);

impl List {
    fn push(&mut self, path: &str) {
        self.text.push_str(path);
        self.ends.push(self.text.len() as u32);
    }

    fn iter(&self) -> impl Iterator<Item = &str> {
        let mut from = 0;
        self.ends.iter().map(move |end| {
            let path = &self.text[from..*end as usize];
            from = *end as usize;
            path
        })
    }

    fn search(&self, query: &str) -> Vec<String> {
        let query = query.replace('\\', "/");
        let mut best: Vec<Rank> = Vec::with_capacity(SHOWN + 1);
        for path in self.iter() {
            let Some(rank) = rank(path, query.as_bytes()) else {
                continue;
            };
            if best.len() == SHOWN && best.last().is_some_and(|last| rank >= *last) {
                continue;
            }
            best.insert(best.partition_point(|other| *other < rank), rank);
            best.truncate(SHOWN);
        }
        best.into_iter().map(|rank| rank.3.to_owned()).collect()
    }
}

fn starts(text: &[u8], query: &[u8]) -> bool {
    text.get(..query.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(query))
}

fn contains(text: &[u8], query: &[u8]) -> bool {
    text.windows(query.len())
        .any(|part| part.eq_ignore_ascii_case(query))
}

/// 按顺序出现就算，中间可以隔着别的字。
fn scattered(text: &[u8], query: &[u8]) -> bool {
    let mut rest = text.iter();
    query
        .iter()
        .all(|want| rest.any(|byte| byte.eq_ignore_ascii_case(want)))
}

fn rank<'a>(path: &'a str, query: &[u8]) -> Option<Rank<'a>> {
    let body = path.strip_suffix('/').unwrap_or(path);
    let depth = body.matches('/').count();
    let (whole, name) = (path.as_bytes(), body.rsplit('/').next()?.as_bytes());
    if query.is_empty() {
        // 还没打字：只列最上面一层，文件夹在前。
        return (depth == 0).then_some((u8::from(!path.ends_with('/')), 0, 0, path));
    }
    let tier = if query.contains(&b'/') {
        // 写到了某个文件夹：先是它自己，再由近到远。
        if starts(whole, query) {
            0
        } else if contains(whole, query) {
            1
        } else if scattered(whole, query) {
            5
        } else {
            return None;
        }
    } else if name.eq_ignore_ascii_case(query) {
        0
    } else if starts(name, query) {
        1
    } else if contains(name, query) {
        2
    } else if contains(whole, query) {
        3
    } else if scattered(name, query) {
        4
    } else if scattered(whole, query) {
        5
    } else {
        return None;
    };
    Some((tier, depth, path.len(), path))
}

/// 一次读取。边读边筛，对话视图放手后随即停下。
#[derive(Default)]
struct Scan {
    list: Mutex<List>,
    done: AtomicBool,
    limited: AtomicBool,
}

impl Scan {
    fn search(&self, query: &str) -> Vec<String> {
        let list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
        list.search(query)
    }

    fn done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    fn limited(&self) -> bool {
        self.limited.load(Ordering::Acquire)
    }

    fn empty(&self) -> bool {
        let list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
        list.ends.is_empty()
    }
}

/// 从 `root` 里的 `base` 读起，路径相对 `root`。
fn walk(root: &Path, base: &str, max: usize, scan: &Weak<Scan>) {
    let rules = Rules::load(root);
    let top = root.to_owned();
    let entries = ::ignore::WalkBuilder::new(join(root, base))
        .standard_filters(false)
        .git_ignore(true)
        .git_exclude(true)
        .require_git(false)
        .max_depth(Some(DEPTH))
        .filter_entry(move |entry| {
            let Ok(path) = entry.path().strip_prefix(&top) else {
                return false;
            };
            let folder = entry.file_type().is_some_and(|kind| kind.is_dir());
            path.as_os_str().is_empty()
                || allowed_name(entry.file_name()) && !rules.contains(path, folder)
        })
        .build();
    let mut batch: Vec<String> = Vec::with_capacity(BATCH);
    let mut count = 0;
    // 返回 false 表示已经没人要了。
    let flush = |batch: &mut Vec<String>| {
        let Some(scan) = scan.upgrade() else {
            return false;
        };
        let mut list = scan.list.lock().unwrap_or_else(PoisonError::into_inner);
        batch.drain(..).for_each(|path| list.push(&path));
        true
    };
    // 没有权限的文件夹跳过，其余照列。
    for entry in entries.flatten() {
        let path = entry.path().strip_prefix(root).ok();
        let Some(path) = path.and_then(Path::to_str).filter(|path| !path.is_empty()) else {
            continue;
        };
        if path.contains('"') || path.chars().any(char::is_control) {
            continue;
        }
        if count == max {
            if let Some(scan) = scan.upgrade() {
                scan.limited.store(true, Ordering::Release);
            }
            break;
        }
        count += 1;
        let folder = entry.file_type().is_some_and(|kind| {
            // 链接到文件夹的只列它自己，不进去。
            kind.is_dir() || kind.is_symlink() && entry.path().is_dir()
        });
        let path = if cfg!(windows) {
            path.replace('\\', "/")
        } else {
            path.to_owned()
        };
        batch.push(if folder { path + "/" } else { path });
        if batch.len() == BATCH && !flush(&mut batch) {
            return;
        }
    }
    if flush(&mut batch)
        && let Some(scan) = scan.upgrade()
    {
        scan.done.store(true, Ordering::Release);
    }
}

/// 逐段接上，不混用两种分隔符；`..` 之类不认，免得走出项目。
fn join(root: &Path, relative: &str) -> PathBuf {
    let parts = relative.split('/').filter(|part| !part.is_empty());
    parts
        .take_while(|part| allowed_name(part.as_ref()))
        .fold(root.to_owned(), |path, part| path.join(part))
}

/// 光标前正在写的「@」：它的位置与后面的字。`known` 是用 Tab 进入的文件夹，名称里可以有空格。
fn writing<'a>(composer: &'a Composer, known: &str) -> Option<(usize, &'a str)> {
    if !composer.buffer.selection().is_empty() {
        return None;
    }
    find(&composer.text()[..composer.buffer.caret], known)
}

fn find<'a>(head: &'a str, known: &str) -> Option<(usize, &'a str)> {
    let start = head.rfind('@')?;
    let query = &head[start + 1..];
    let rest = query.strip_prefix(known).unwrap_or(query);
    // `a@b.c`、`node_modules/@types` 里的不算。中文后面不必空格。
    let before = head[..start].chars().next_back();
    let apart = before
        .is_none_or(|c| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '.' | '-' | '/' | '\\'));
    (apart && query.len() <= 512 && !rest.contains(char::is_whitespace)).then_some((start, query))
}

#[derive(Default)]
pub(super) struct Mention {
    /// 清单打开着：「@」在正文里的位置。
    open: Option<usize>,
    /// 用户按 Esc 关掉的那个「@」，继续打字也不再弹。
    dismissed: Option<usize>,
    query: String,
    /// 用 Tab 进入的文件夹。
    inside: String,
    scan: Option<Arc<Scan>>,
    /// 正在重读的一份，读完再换上，清单不会先空一下。
    next: Option<Arc<Scan>>,
    read: Option<Instant>,
    base: String,
    /// 整个项目太大，要从写到的文件夹读起。
    large: bool,
    rows: Vec<String>,
    /// 筛完了当前这几个字。
    settled: bool,
    chosen: usize,
    scroll: ScrollHandle,
    serial: u64,
}

impl Mention {
    fn close(&mut self) {
        self.open = None;
        self.inside.clear();
        self.query.clear();
        self.rows.clear();
        self.settled = false;
        self.serial += 1;
    }

    /// 该用哪一份来筛。重读的那份读完就换上；它什么都没有而旧的有时，仍用旧的。
    fn current(&mut self) -> Option<Arc<Scan>> {
        if self.scan.is_none() || self.next.as_ref().is_some_and(|next| next.done()) {
            let next = self.next.take();
            if let Some(next) = next.filter(|next| self.scan.is_none() || !next.empty()) {
                self.scan = Some(next);
            }
        }
        let scan = self.scan.clone()?;
        self.large |= self.base.is_empty() && scan.limited();
        Some(scan)
    }

    /// 换上新筛出的清单，用户选着的那一项尽量不动。
    fn fill(&mut self, rows: Vec<String>, settled: bool) {
        let kept = self.rows.get(self.chosen).filter(|_| self.chosen > 0);
        let kept = kept.and_then(|path| rows.iter().position(|row| row == path));
        self.chosen = kept.unwrap_or(0);
        self.rows = rows;
        self.settled = settled;
    }
}

impl Workspace {
    /// 正文或光标变了之后调用。只有打字会弹出清单，粘贴与翻看历史不会。
    pub(super) fn chat_mention(&mut self, id: u64, typing: bool, cx: &mut Context<Self>) {
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        let mention = &mut view.mention;
        let Some((at, query)) = writing(&view.composer, &mention.inside) else {
            if mention.open.is_some() {
                mention.close();
                cx.notify();
            }
            mention.dismissed = None;
            return;
        };
        let opening = mention.open != Some(at);
        if opening && (!typing || mention.dismissed == Some(at)) {
            if mention.open.is_some() {
                mention.close();
                cx.notify();
            }
            return;
        }
        if !opening && mention.query == query {
            return;
        }
        if opening {
            mention.close();
            mention.open = Some(at);
        }
        mention.query = query.to_owned();
        mention.chosen = 0;
        mention.scroll.scroll_to_item(0);
        // 项目太大时只读写到的那个文件夹。
        let dir = query.rsplit_once(['/', '\\']).map_or("", |(dir, _)| dir);
        let base = if mention.large { dir } else { "" }.to_owned();
        let stale = opening && mention.read.is_none_or(|at| at.elapsed() >= FRESH);
        if stale || mention.base != base {
            mention.base.clone_from(&base);
            mention.read = Some(Instant::now());
            let scan = Arc::new(Scan::default());
            let weak = Arc::downgrade(&scan);
            mention.next = Some(scan);
            if let Some(meta) = self.tab(id).and_then(|t| t.remote.clone()) {
                if let Some(host_arc) = self.plugins.shared_host() {
                    let prefix = base.clone();
                    cx.background_spawn(async move {
                        let resp = host_arc
                            .lock()
                            .ok()
                            .and_then(|h| h.plugin_bridge(&meta.plugin_id).cloned())
                            .and_then(|bridge| {
                                bridge
                                    .call(
                                        "telemetry.mention_paths",
                                        serde_json::json!({
                                            "hostId": meta.host_id,
                                            "remoteProjectId": meta.remote_project_id,
                                            "prefix": prefix,
                                            "limit": MAX,
                                        }),
                                        Duration::from_secs(10),
                                    )
                                    .ok()
                            });
                        if let Some(scan) = weak.upgrade() {
                            if let Some(val) = resp {
                                if val["truncated"].as_bool() == Some(true) {
                                    scan.limited.store(true, Ordering::Release);
                                }
                                if let Some(arr) = val["paths"].as_array() {
                                    let mut list =
                                        scan.list.lock().unwrap_or_else(PoisonError::into_inner);
                                    for item in arr {
                                        if let Some(p) = item.as_str() {
                                            list.push(p);
                                        }
                                    }
                                }
                            }
                            scan.done.store(true, Ordering::Release);
                        }
                    })
                    .detach();
                } else if let Some(scan) = weak.upgrade() {
                    scan.done.store(true, Ordering::Release);
                }
            } else if let Some(root) = self.session(id).map(|session| session.cwd.clone()) {
                cx.background_spawn(async move { walk(&root, &base, MAX, &weak) })
                    .detach();
            }
        }
        self.chat_mention_search(id, cx);
        cx.notify();
    }

    fn chat_mention_search(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.chat_mut(id) else {
            return;
        };
        view.mention.serial += 1;
        let serial = view.mention.serial;
        let life = Arc::downgrade(&view.life);
        cx.spawn(async move |this, cx| {
            loop {
                let job = this.update(cx, |ui, _| {
                    let view = ui.chat_mut(id)?;
                    let mention = &mut view.mention;
                    (life.strong_count() > 0 && mention.serial == serial)
                        .then(|| Some((mention.current()?, mention.query.clone())))?
                });
                let Ok(Some((scan, query))) = job else { return };
                let work = cx.background_spawn(async move {
                    // 先看读完没有再筛，最后一批才不会漏掉。
                    let done = scan.done();
                    (scan.search(&query), done)
                });
                let (rows, done) = work.await;
                let more = this.update(cx, |ui, cx| {
                    let mention = &mut ui.chat_mut(id)?.mention;
                    if mention.serial != serial {
                        return None;
                    }
                    let settled = done && mention.next.is_none();
                    if mention.rows != rows || mention.settled != settled {
                        mention.fill(rows, settled);
                        cx.notify();
                    }
                    (!settled).then_some(())
                });
                if !matches!(more, Ok(Some(()))) {
                    return;
                }
                cx.background_executor().timer(STEP).await;
            }
        })
        .detach();
    }

    /// 清单打开时的按键。返回 true 表示已经处理。
    pub(super) fn chat_mention_key(
        &mut self,
        id: u64,
        name: &str,
        held: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.preedit.is_empty() {
            return false;
        }
        let Some(view) = self.chat_mut(id) else {
            return false;
        };
        let mention = &mut view.mention;
        let here = writing(&view.composer, &mention.inside).map(|(at, _)| at);
        if mention.open.is_none() || mention.open != here {
            return false;
        }
        let count = mention.rows.len();
        match name {
            "escape" => {
                let at = mention.open;
                mention.close();
                mention.dismissed = at;
            }
            "up" | "down" if count > 0 => {
                let step = if name == "up" { count - 1 } else { 1 };
                mention.chosen = (mention.chosen + step) % count;
                mention.scroll.scroll_to_item(mention.chosen);
            }
            "enter" | "tab" if count > 0 => {
                if !held {
                    let at = mention.chosen;
                    self.chat_mention_pick(id, at, name == "tab", cx);
                }
            }
            // 刚弹出、还没读到东西，别把写了一半的话发出去。
            "enter" if !mention.settled && mention.read.is_some_and(|at| at.elapsed() < WAIT) => {}
            _ => return false,
        }
        cx.notify();
        true
    }

    /// 选定一项。`enter` 为真时，文件夹是进去接着选。
    fn chat_mention_pick(&mut self, id: u64, index: usize, enter: bool, cx: &mut Context<Self>) {
        let is_remote = self.tab(id).is_some_and(|t| t.is_remote());
        let root = if is_remote {
            Some(PathBuf::new())
        } else {
            self.session(id).map(|session| session.cwd.clone())
        };
        let Some((view, root)) = self.chat_mut(id).zip(root) else {
            return;
        };
        let (Some(at), Some(path)) = (view.mention.open, view.mention.rows.get(index).cloned())
        else {
            return;
        };
        let buffer = &mut view.composer.buffer;
        let caret = buffer.caret;
        if at >= caret {
            return;
        }
        let folder = path.ends_with('/');
        if enter && folder {
            buffer.jump(at + 1, false);
            buffer.jump(caret, true);
            view.composer.insert(&path);
            view.mention.inside = path;
            self.chat_mention(id, true, cx);
            return;
        }
        buffer.jump(at, false);
        buffer.jump(caret, true);
        view.mention.close();
        if is_remote {
            let trimmed = path.trim_end_matches('/');
            let name = trimmed.rsplit('/').next().unwrap_or(trimmed).to_owned();
            let reference = format!("@{trimmed}");
            let kind = if folder {
                super::composer::Kind::Folder
            } else {
                super::composer::Kind::File
            };
            view.composer.attach(&name, reference, kind, 0);
            cx.notify();
            return;
        }
        if !self.chat_refer(id, &join(&root, &path), Some(folder)) {
            if let Some(view) = self.chat_mut(id) {
                view.composer.buffer.jump(caret, false);
            }
            self.show(
                self.t("这个路径无法引用", "This path cannot be referenced"),
                cx,
            );
        }
        cx.notify();
    }

    /// 输入框上方的清单。
    pub(super) fn chat_mentions(
        &self,
        id: u64,
        view: &View,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let mention = &view.mention;
        let here = writing(&view.composer, &mention.inside).map(|(at, _)| at);
        if mention.open.is_none() || mention.open != here || self.active() != Some(id) {
            return None;
        }
        let rows = mention.rows.iter().enumerate().map(|(index, path)| {
            let body = path.strip_suffix('/').unwrap_or(path);
            let (dir, name) = body.rsplit_once('/').unwrap_or(("", body));
            let glyph = if body.len() < path.len() {
                crate::artwork::folder(name, false, 16.)
            } else {
                crate::artwork::file(name, 16.)
            };
            let on = index == mention.chosen;
            row()
                .id(("chat-mention", index))
                .flex_none()
                .w_full()
                .min_w_0()
                .h(px(ROW))
                .px(px(9.))
                .gap(px(8.))
                .rounded(px(7.))
                .cursor_pointer()
                .map(|el| {
                    if on {
                        el.bg(rgb(mix(p.menu_surface(), p.primary, 24)))
                    } else {
                        el.hover(move |s| s.bg(rgb(mix(p.panel, p.text, 7))))
                    }
                })
                .child(glyph.flex_none())
                .child(
                    text(name.to_owned(), 12.5, p.text)
                        .flex_none()
                        .max_w(relative(0.7))
                        .truncate(),
                )
                .child(
                    text(dir.to_owned(), 11.5, p.muted)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                // 点选不能让输入框失去焦点。
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |ui, _, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.chat_mention_pick(id, index, false, cx);
                }))
        });
        let limited = mention.scan.as_ref().is_some_and(|scan| scan.limited());
        let note = if mention.rows.is_empty() {
            if mention.settled {
                self.t("没有匹配的文件", "No matching files")
            } else {
                self.t("正在读取…", "Reading…")
            }
        } else if limited {
            self.t(
                "文件太多，只列了一部分。先写出文件夹，如 @src/",
                "Too many files to list them all. Name a folder first, e.g. @src/",
            )
        } else {
            self.t(
                "↑↓ 选择 · 回车 引用 · Tab 进入文件夹 · Esc 关闭",
                "↑↓ Select · Enter to reference · Tab to open a folder · Esc to close",
            )
        };
        let list = (!mention.rows.is_empty()).then(|| {
            col()
                .id(("chat-mention-list", id))
                .w_full()
                .max_h(px(ROW * 9.5))
                .overflow_y_scroll()
                .track_scroll(&mention.scroll)
                .children(rows)
        });
        let panel = p
            .floating_menu(("chat-mentions", id))
            .absolute()
            .bottom(relative(1.))
            .left_0()
            .mb(px(8.))
            .w_full()
            .max_w(px(560.))
            .children(list)
            .child(
                div()
                    .px(px(9.))
                    .py(px(5.))
                    .child(text(note, 11., p.muted).truncate()),
            );
        Some(gpui::deferred(panel).with_priority(2).into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn read(root: &Path, base: &str, max: usize) -> Arc<Scan> {
        let scan = Arc::new(Scan::default());
        walk(root, base, max, &Arc::downgrade(&scan));
        assert!(scan.done());
        scan
    }

    #[test]
    fn an_at_sign_starts_a_mention_only_on_its_own() {
        let at = |head: &str| find(head, "").map(|(at, query)| (at, query.to_owned()));
        assert_eq!(at("@"), Some((0, String::new())));
        assert_eq!(at("看 @src/ma"), Some((4, "src/ma".into())));
        // 中文后面不必空格。
        assert_eq!(at("看@src"), Some((3, "src".into())));
        for text in ["", "a@b.c", "node_modules/@types", "@src 然后", "看 @a\n"] {
            assert_eq!(at(text), None, "{text}");
        }
        // 用 Tab 进入的文件夹名称里可以有空格，后面打的字不行。
        assert_eq!(find("@我的 文件/a", "我的 文件/"), Some((0, "我的 文件/a")));
        assert_eq!(find("@我的 文件/a b", "我的 文件/"), None);
    }

    #[test]
    fn the_closest_match_comes_first() {
        let mut list = List::default();
        for path in [
            "src/",
            "src/net/",
            "src/net/server.rs",
            "src/internet.rs",
            "docs/",
            "docs/network.md",
            "README.md",
            "n/e/t.rs",
        ] {
            list.push(path);
        }
        // 还没打字时只列最上面一层，文件夹在前。
        assert_eq!(list.search(""), ["docs/", "src/", "README.md"]);
        assert_eq!(
            list.search("NET"),
            [
                "src/net/",
                "docs/network.md",
                "src/internet.rs",
                "src/net/server.rs",
                "n/e/t.rs"
            ]
        );
        assert_eq!(
            list.search("src/"),
            ["src/", "src/net/", "src/internet.rs", "src/net/server.rs"]
        );
        assert_eq!(list.search("src\\net\\s"), ["src/net/server.rs"]);
        assert_eq!(list.search("srv"), ["src/net/server.rs"]);
        assert!(list.search("zzz").is_empty());
    }

    #[test]
    fn ignored_folders_are_never_entered() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        for path in [
            "src/main.rs",
            "src/.gitignore",
            "src/made/out.rs",
            "target/a.rs",
            "node_modules/x/index.js",
            ".git/config",
            ".github/ci.yml",
            "我的 文件/a b.txt",
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, "")?;
        }
        fs::write(root.join("src/.gitignore"), "made/\n")?;
        let all = |scan: &Scan| {
            let list = scan.list.lock().unwrap();
            let mut all: Vec<_> = list.iter().map(str::to_owned).collect();
            all.sort();
            all
        };
        let kept = [
            ".github/",
            ".github/ci.yml",
            "src/",
            "src/.gitignore",
            "src/main.rs",
            "我的 文件/",
            "我的 文件/a b.txt",
        ];
        // 没有 .gitignore 时用文件树的缺省规则。
        assert_eq!(all(&read(root, "", MAX)), kept);
        fs::write(root.join(".gitignore"), "/target\n")?;
        let listed = all(&read(root, "", MAX));
        assert!(listed.contains(&"node_modules/x/index.js".to_owned()));
        assert!(!listed.iter().any(|path| path.starts_with("target")));

        // 只读一个文件夹时，路径仍相对项目。
        assert_eq!(
            all(&read(root, "我的 文件", MAX)),
            ["我的 文件/", "我的 文件/a b.txt"]
        );
        // 走不出项目。
        assert_eq!(join(root, "../../etc"), root);
        let few = read(root, "", 2);
        assert!(few.limited() && all(&few).len() == 2);
        Ok(())
    }

    #[test]
    fn a_fresh_reading_replaces_the_old_one_when_it_is_complete() {
        let filled = |path: &str, done: bool| {
            let scan = Scan::default();
            scan.list.lock().unwrap().push(path);
            scan.done.store(done, Ordering::Release);
            Arc::new(scan)
        };
        let mut mention = Mention {
            next: Some(filled("旧", true)),
            ..Default::default()
        };
        let rows = |mention: &mut Mention| mention.current().unwrap().search("");
        assert_eq!(rows(&mut mention), ["旧"]);
        mention.next = Some(filled("新", false));
        assert_eq!(rows(&mut mention), ["旧"]);
        let next = mention.next.clone().unwrap();
        next.done.store(true, Ordering::Release);
        assert_eq!(rows(&mut mention), ["新"]);
        assert!(mention.next.is_none());
        // 选着的那一项跟着走。
        mention.fill(vec!["a".into(), "b".into()], false);
        mention.chosen = 1;
        mention.fill(vec!["0".into(), "a".into(), "b".into()], true);
        assert_eq!(mention.chosen, 2);
    }
}
