//! One subscription per visible workspace. The callback only filters and
//! coalesces paths: filesystem access and Git belong to the refresh workers.
use super::{sync::Changes, *};
use crate::{model::Panel, workspace::Page};
use async_channel::Sender;
use gpui::{Task, Window};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

const DEBOUNCE: Duration = Duration::from_millis(600);
const FALLBACK: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Monitor {
    active: bool,
    subscription: Option<Subscription>,
    // 远程项目没有文件监听，Git 面板打开时定时读取。
    remote_git: Option<(PathBuf, Task<()>)>,
}

struct Subscription {
    project: u64,
    root: PathBuf,
    queue: Queue,
    _task: Task<()>,
}

#[derive(Clone)]
struct Queue {
    changes: Arc<Mutex<Changes>>,
    wake: Sender<()>,
}

impl Queue {
    fn push(&self, change: impl FnOnce(&mut Changes)) {
        let mut pending = self.changes.lock().unwrap_or_else(|e| e.into_inner());
        change(&mut pending);
        if !pending.empty() {
            let _ = self.wake.try_send(());
        }
    }

    fn take(&self) -> Changes {
        std::mem::take(&mut *self.changes.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

fn record(root: &Path, event: Event, changes: &mut Changes) {
    if matches!(event.kind, EventKind::Access(_)) {
        return;
    }
    if event.need_rescan() || event.paths.is_empty() {
        changes.all();
        return;
    }
    for path in event.paths {
        let Ok(path) = path.strip_prefix(root) else {
            continue;
        };
        if path.as_os_str().is_empty() {
            changes.all();
            continue;
        }
        if let Ok(rest) = path.strip_prefix(".git") {
            if matches!(rest.to_str(), Some("" | "HEAD" | "index" | "packed-refs"))
                || rest.starts_with("refs")
            {
                changes.git = true;
            }
            continue;
        }
        if path.extension().is_some_and(|e| e == "lock")
            || path.components().any(|c| {
                matches!(
                    c.as_os_str().to_str(),
                    Some(
                        ".git"
                            | ".gitnexus"
                            | ".next"
                            | ".trellis"
                            | "build"
                            | "coverage"
                            | "dist"
                            | "node_modules"
                            | "out"
                            | "target"
                    )
                )
            })
        {
            continue;
        }
        changes.add(path);
    }
}

fn subscribe(root: &Path, queue: Queue) -> Option<RecommendedWatcher> {
    if !crate::local_fs::local_drive_metadata(root)?.is_dir() {
        return None;
    }
    operations::checked_root(root).ok()?;
    #[cfg(target_os = "macos")]
    let root = &root.canonicalize().ok()?;
    let base = root.to_owned();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        queue.push(|pending| match event {
            Ok(event) => record(&base, event, pending),
            Err(_) => pending.lost(),
        });
    })
    .ok()?;
    watcher.watch(root, RecursiveMode::Recursive).ok()?;
    Some(watcher)
}

impl Workspace {
    pub(crate) fn observe_project_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.files.monitor.active = window.is_visible() && window.is_window_active();
        cx.observe_window_activation(window, |ui, window, cx| {
            ui.files.monitor.active = window.is_visible() && window.is_window_active();
            ui.update_subscription(cx);
        })
        .detach();
        cx.observe_window_visibility(window, |ui, _, window, cx| {
            ui.files.monitor.active = window.is_visible() && window.is_window_active();
            ui.update_subscription(cx);
        })
        .detach();
        cx.observe_self(Self::update_subscription).detach();
        self.update_subscription(cx);
    }

    /// 窗口可见且在前台。装饰性的动画只在这时推进。
    pub(crate) fn in_front(&self) -> bool {
        self.files.monitor.active
    }

    fn watching_project(&self) -> Option<(u64, PathBuf)> {
        if !self.files.monitor.active || self.page != Page::Desk {
            return None;
        }
        if let Some(place) = self.remote_scope() {
            let used = self.in_files() || self.has_file_tabs();
            return (used && self.files_gate().is_none()).then(|| (0, place.path()));
        }
        let p = self.project()?;
        if p.ssh.is_some() || !p.path.is_absolute() {
            return None;
        }
        let git = self.prefs.panel == Some(Panel::Git) && !self.prefs.workspace_layout.panel_hidden;
        (self.in_files() || git || self.has_file_tabs() || self.chat_footer_needs_git())
            .then(|| (p.id, p.path.clone()))
    }

    fn poll_remote_git(&mut self, cx: &mut Context<Self>) {
        self.sync_git_scope(cx);
        let root = self.polled_git_root().filter(|_| self.files.monitor.active);
        if self.files.monitor.remote_git.as_ref().map(|(at, _)| at) == root.as_ref() {
            return;
        }
        self.files.monitor.remote_git = root.map(|root| {
            // 补上窗口在后台时错过的变化。
            if !self.git.scanning() {
                self.refresh_file_git(cx);
            }
            let task = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(FALLBACK).await;
                    if this
                        .update(cx, |ui, cx| {
                            ui.refresh_file_git(cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            });
            (root, task)
        });
    }

    fn update_subscription(&mut self, cx: &mut Context<Self>) {
        self.sync_file_scope(cx);
        self.poll_remote_git(cx);
        let Some((project, root)) = self.watching_project() else {
            self.files.monitor.subscription = None;
            return;
        };
        if self
            .files
            .monitor
            .subscription
            .as_ref()
            .is_some_and(|s| s.project == project && s.root == root)
        {
            return;
        }
        let watched = root.clone();
        let (wake, rx) = async_channel::bounded(1);
        let queue = Queue {
            changes: Default::default(),
            wake,
        };
        let worker = queue.clone();
        let folder = root.clone();
        let task = cx.spawn(async move |this, cx| {
            let sender = worker.clone();
            let (watcher, outside) = cx
                .background_spawn(async move {
                    // 远程项目没有文件监听，改为定时读取。
                    if is_remote(&folder) {
                        return (None, true);
                    }
                    let watcher = subscribe(&folder, sender);
                    // Worktrees and subdirectories may have their Git metadata
                    // outside the selected project. Never follow a gitdir pointer here.
                    let outside = !folder
                        .join(".git")
                        .symlink_metadata()
                        .is_ok_and(|m| m.is_dir() && !is_link(&m));
                    (watcher, outside)
                })
                .await;
            let mut poll = if watcher.is_none() || outside {
                Some(Self::poll_files(worker.clone(), watcher.is_none(), cx))
            } else {
                None
            };
            // Catch changes made while unfocused or during watcher setup.
            worker.push(Changes::all);
            while rx.recv().await.is_ok() {
                cx.background_executor().timer(DEBOUNCE).await;
                let changes = worker.take();
                if changes.empty() {
                    continue;
                }
                if changes.lost_events {
                    poll = Some(Self::poll_files(worker.clone(), true, cx));
                }
                let next = this.update(cx, |ui, cx| {
                    if ui.watching_project() != Some((project, root.clone())) {
                        return None;
                    }
                    Some(ui.plan_refresh(changes, cx))
                });
                let Ok(Some(plan)) = next else { break };
                let Some(plan) = plan else { continue };
                let result = cx.background_spawn(async move { plan.read() }).await;
                if this
                    .update(cx, |ui, cx| {
                        if ui.watching_project() == Some((project, root.clone())) {
                            ui.apply_refresh(result, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
            drop((watcher, poll));
        });
        self.files.monitor.subscription = Some(Subscription {
            project,
            root: watched,
            queue,
            _task: task,
        });
    }

    fn poll_files(queue: Queue, full: bool, cx: &mut gpui::AsyncApp) -> Task<()> {
        let executor = cx.background_executor().clone();
        cx.background_spawn(async move {
            loop {
                executor.timer(FALLBACK).await;
                if queue.wake.is_closed() {
                    break;
                }
                queue.push(|pending| {
                    if full {
                        pending.all();
                    } else {
                        pending.git = true;
                    }
                });
            }
        })
    }

    pub(super) fn defer_file_refresh(&self) {
        if let Some(s) = &self.files.monitor.subscription {
            s.queue.push(Changes::all);
        }
    }

    pub(super) fn refresh_files_now(&mut self, cx: &mut Context<Self>) {
        if self.files.monitor.subscription.is_some() {
            self.defer_file_refresh();
        } else {
            self.load_files(cx);
            self.refresh_local_git(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_generated_trees_and_locks_but_keeps_index_and_head() {
        let root = Path::new("project");
        let add = |path: &str| {
            let mut changes = Changes::default();
            record(
                root,
                Event::new(EventKind::Any).add_path(root.join(path)),
                &mut changes,
            );
            changes
        };
        for path in [
            "src/target/a",
            "node_modules/a",
            "a.lock",
            ".git/index.lock",
            ".git/objects/foo",
        ] {
            assert!(add(path).empty(), "{path}");
        }
        for path in [".git/index", ".git/HEAD", ".git/refs/heads/feature"] {
            assert!(add(path).git, "{path}");
        }
        assert!(!add("src/文件.rs").empty());
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn native_watcher_receives_a_real_write_in_a_nested_folder() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("nested")).unwrap();
        let (wake, rx) = async_channel::bounded(1);
        let queue = Queue {
            wake,
            changes: Default::default(),
        };
        let _watch = subscribe(root, queue.clone()).expect("watch a local temporary directory");
        let path = root.join("nested/test.txt");
        for i in 0..40 {
            if i % 5 == 0 {
                fs::write(&path, format!("version {i}")).unwrap();
            }
            std::thread::sleep(Duration::from_millis(75));
            if rx.try_recv().is_ok() && !queue.take().empty() {
                return;
            }
        }
        panic!("no change event for a local file write");
    }
}
