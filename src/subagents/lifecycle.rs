//! 每个实时子任务独立到期。定时器与后台文件扫描分开，父标签隐藏、
//! 分屏拖动或子任务没有新输出时也能按时移除标签。
use super::{Pane, Workspace};
use gpui::Context;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

// 原版 SUBAGENT_CHILD_JSONL_CLOSE_DELAY_MS。此处只展示已核实的子转录，
// 不存在原版的无正文生命周期占位卡（该类卡片才使用 1.5 秒）。
const CHILD_CLOSE_DELAY: Duration = Duration::from_secs(10);

impl Pane {
    pub(super) fn schedule_close(&mut self, now: Instant, delay: Option<Duration>) {
        // 从历史页打开或明确关联的记录是阅读目标，而非本次进程派发的任务。
        if self.linked_manually {
            return;
        }
        for child in &self.items {
            if child.ended || self.stopped.contains(&child.id) {
                self.closing
                    .entry(child.id.clone())
                    .or_insert(now + delay.unwrap_or(CHILD_CLOSE_DELAY));
            }
        }
    }

    pub(super) fn arm_close_timer(&mut self, owner: u64, cx: &mut Context<Workspace>) {
        let Some(next) = self.closing.values().copied().min() else {
            self.close_timer = None;
            return;
        };
        if self.close_timer.as_ref().is_some_and(|(at, _)| *at == next) {
            return;
        }
        // 每个父窗格仅等最近一次到期。替换或销毁窗格时 Task 一起取消。
        let timer = cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(next.saturating_duration_since(Instant::now()))
                .await;
            let _ = view.update(cx, |ui, cx| {
                let Some(pane) = ui.agents.panes.get_mut(&owner) else {
                    return;
                };
                pane.close_timer = None;
                let changed = pane.close_if_due(Instant::now());
                pane.arm_close_timer(owner, cx);
                if !pane.open {
                    ui.agents.release_reader(owner);
                }
                if changed {
                    cx.notify();
                }
            });
        });
        self.close_timer = Some((next, timer));
    }

    pub(super) fn close_if_due(&mut self, now: Instant) -> bool {
        if !self.closing.values().any(|at| *at <= now) {
            return false;
        }
        // 旧扫描快照可能包含已过期的标签。即使文件继续追加，也只允许新的 Start 重新激活它。
        self.revision += 1;
        let dismissed = Arc::make_mut(&mut self.dismissed);
        self.closing.retain(|id, at| {
            if *at > now {
                return true;
            }
            self.stopped.remove(id);
            self.roles.remove(id);
            self.saved.remove(id);
            dismissed.insert(id.clone());
            false
        });
        self.items.retain(|child| !dismissed.contains(&child.id));
        if self.items.is_empty() {
            // 不取消尚未落盘的其他 Start，也不重置其发现时间范围。
            self.open = false;
            self.loading = false;
            self.snapshot = None;
            self.selected = None;
            self.conversation = Default::default();
            self.scroll = Default::default();
            self.saved.clear();
            self.pending.retain(|_, until| *until > now);
            if self.pending.is_empty() && self.requested.is_none() {
                self.until = now;
            }
        } else if self
            .selected
            .as_ref()
            .is_none_or(|id| dismissed.contains(id))
        {
            let index = self
                .items
                .iter()
                .position(|item| !self.ended(item))
                .unwrap_or_default();
            self.selected = None;
            self.switch(Some(self.items[index].id.clone()));
            self.scroll.scroll_to_item(index);
            self.refresh();
        }
        true
    }
}
