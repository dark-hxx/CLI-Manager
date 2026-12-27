//! 只跟随已经定位的主转录，不为估算另扫目录、不根据工作目录推断会话。
use super::{Pane, Source, Workspace, discovery};
use crate::{
    model::Tool,
    session_history,
    session_history::{
        DailyReport as History,
        context_composition::{Composition, CompositionLog},
    },
};
use gpui::{AsyncWindowContext, Context, WeakEntity, Window};
use std::{
    io,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

pub(super) struct Estimate {
    owner: Weak<()>,
    usage: Arc<session_history::LinkedSample>,
}

/// 已唤醒过采样的目标：主会话，以及是否需要上下文构成。
pub(super) struct Target {
    owner: Weak<()>,
    composition: bool,
}

// 目标首次出现或变化时返回 true。目标消失只清除记录，不唤醒采样。
fn retarget(last: &mut Option<Target>, now: Option<Target>) -> bool {
    let changed = match (&*last, &now) {
        (Some(old), Some(new)) => {
            !old.owner.ptr_eq(&new.owner) || old.composition != new.composition
        }
        (None, Some(_)) => true,
        (_, None) => false,
    };
    *last = now;
    changed
}

/// 上下文构成与用量统计各自解析：任一失败都不影响另一项。
pub(super) struct Breakdown {
    owner: Weak<()>,
    log: Arc<Mutex<CompositionLog>>,
    result: Result<Option<Arc<Composition>>, ()>,
}

pub(crate) enum CompositionState<'a> {
    Ready(&'a Composition),
    Loading,
    Failed,
    /// 尚未关联会话，或会话还没有产生请求用量。
    Waiting,
    Unsupported,
}

fn compose(
    source: &Source,
    log: &Mutex<CompositionLog>,
    current: impl Fn() -> bool,
) -> io::Result<Option<Arc<Composition>>> {
    if !current() || !session_history::valid_id(&source.parent) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut file = discovery::linked_parent(source)?;
    let mut log = log.lock().unwrap_or_else(|error| error.into_inner());
    log.read(&mut file, &current)
}

fn sample(
    source: &Source,
    cached: Option<&session_history::LinkedSample>,
    current: impl Fn() -> bool,
) -> io::Result<Option<session_history::LinkedSample>> {
    if !current() || !discovery::valid_live_id(source.tool, &source.parent) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if discovery::extra_live(source.tool) {
        let file = if source.tool == Tool::OpenCode {
            None
        } else {
            Some(discovery::open_extra_parent(source)?)
        };
        return session_history::linked_extra_sample(
            source.tool,
            &source.parent,
            &source.file,
            file,
            cached,
            &current,
        );
    }
    let mut file = discovery::linked_parent(source)?;
    session_history::linked_sample(source.tool, &source.parent, &mut file, cached, &current)
}

impl Workspace {
    pub(crate) fn refresh_linked_estimate(&self) {
        if let Some(sender) = &self.agents.refresh {
            let _ = sender.try_send(());
        }
    }

    // 每次绘制时调用，只比较标识。切换标签、打开面板或刚关联会话时立即采样，不等下一轮定时。
    pub(crate) fn wake_linked_estimate(&mut self) {
        let now = self.estimate_pane().map(|pane| Target {
            owner: Arc::downgrade(&pane.lifetime),
            composition: self.composition_pane().is_some(),
        });
        if retarget(&mut self.agents.sampled, now) {
            self.refresh_linked_estimate();
        }
    }

    fn live_stats_visible(&self) -> bool {
        self.page == crate::workspace::Page::Desk
            && self.is_stats_open()
            && self.preferences.side_view == crate::settings::SideView::Stats
    }

    // 只在卡片可见时解析，底栏单独启用估算不读取构成。
    fn composition_pane(&self) -> Option<&Pane> {
        (self.live_stats_visible() && self.prefs.appearance.sidebar.shows_composition())
            .then(|| self.estimate_pane())?
            .filter(|pane| matches!(pane.source.tool, Tool::Claude | Tool::Codex))
    }

    pub(crate) fn linked_composition(&self) -> CompositionState<'_> {
        let Some(pane) = self.composition_pane() else {
            let tool = self
                .active()
                .and_then(|id| self.tab(id))
                .map(|tab| tab.tool);
            return match tool {
                Some(tool) if !tool.is_shell() && !matches!(tool, Tool::Claude | Tool::Codex) => {
                    CompositionState::Unsupported
                }
                _ => CompositionState::Waiting,
            };
        };
        match self
            .agents
            .breakdown
            .as_ref()
            .filter(|last| last.owner.as_ptr() == Arc::as_ptr(&pane.lifetime))
        {
            None => CompositionState::Loading,
            Some(last) => match &last.result {
                Ok(Some(data)) => CompositionState::Ready(data),
                Ok(None) => CompositionState::Waiting,
                Err(()) => CompositionState::Failed,
            },
        }
    }

    fn estimate_pane(&self) -> Option<&Pane> {
        let usage_card = self.live_stats_visible() && self.prefs.appearance.sidebar.shows_usage();
        if !(self.prefs.appearance.info_enabled || usage_card)
            || (self.active().is_none() && !self.agents.reading)
        {
            return None;
        }
        let id = self.agent_owner()?;
        let pane = self.agents.panes.get(&id)?;
        (!pane.source.file.as_os_str().is_empty() && self.agent_can_link(id, &pane.source))
            .then_some(pane)
    }

    pub(crate) fn linked_usage(&self) -> Option<&History> {
        self.linked_report()
            .filter(|report| !report.rows.is_empty())
    }

    pub(crate) fn linked_report(&self) -> Option<&History> {
        let estimate = self.agents.estimate.as_ref()?;
        let pane = self.estimate_pane()?;
        (estimate.owner.as_ptr() == Arc::as_ptr(&pane.lifetime)).then_some(estimate.usage.report())
    }

    pub(crate) fn start_linked_estimates(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (sender, refresh) = async_channel::bounded(1);
        self.agents.refresh = Some(sender);
        // 与系统采样、子窗正文扫描分离，全窗最多一项估算任务，且只缓存一份计数。
        cx.spawn_in(window, async move |view, cx| {
            loop {
                Self::wait_for_sample(
                    cx.background_executor().timer(Duration::from_secs(4)),
                    &refresh,
                )
                .await;
                let Ok(job) = view.update_in(cx, |ui, window, cx| {
                    let Some(pane) = ui.estimate_pane().filter(|_| window.is_visible()) else {
                        // 窗口恢复显示后重新唤醒。
                        ui.agents.sampled = None;
                        if ui.agents.estimate.take().is_some() {
                            cx.notify();
                        }
                        return None;
                    };
                    let owner = Arc::downgrade(&pane.lifetime);
                    let cached = ui
                        .agents
                        .estimate
                        .as_ref()
                        .filter(|last| last.owner.ptr_eq(&owner))
                        .map(|last| last.usage.clone());
                    Some((owner, pane.source.clone(), cached))
                }) else {
                    break;
                };
                let Some((owner, source, cached)) = job else {
                    if !Self::refresh_composition(&view, cx).await {
                        break;
                    }
                    continue;
                };
                let key = owner.clone();
                let result =
                    cx.background_executor()
                        .spawn(async move {
                            sample(&source, cached.as_deref(), || key.strong_count() > 0)
                        })
                        .await;
                if view
                    .update_in(cx, |ui, window, cx| {
                        // 相同标签也可重新关联，旧任务绝不能写到新主会话。
                        if !window.is_visible()
                            || ui
                                .estimate_pane()
                                .is_none_or(|pane| owner.as_ptr() != Arc::as_ptr(&pane.lifetime))
                        {
                            if !window.is_visible() {
                                ui.agents.sampled = None;
                            }
                            if ui.agents.estimate.take().is_some() {
                                cx.notify();
                            }
                            return;
                        }
                        match result {
                            Ok(None) => return,
                            Ok(Some(usage)) => {
                                ui.agents.estimate = Some(Estimate {
                                    owner,
                                    usage: Arc::new(usage),
                                });
                            }
                            Err(_) => {
                                if ui.agents.estimate.take().is_none() {
                                    return;
                                }
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                    || !Self::refresh_composition(&view, cx).await
                {
                    break;
                }
            }
        })
        .detach();
    }

    // 返回 false 表示窗口已关闭。
    async fn refresh_composition(view: &WeakEntity<Self>, cx: &mut AsyncWindowContext) -> bool {
        let Ok(job) = view.update_in(cx, |ui, window, _| {
            let Some(pane) = ui.composition_pane().filter(|_| window.is_visible()) else {
                ui.agents.breakdown = None;
                return None;
            };
            let owner = Arc::downgrade(&pane.lifetime);
            let log = match &ui.agents.breakdown {
                Some(last) if last.owner.ptr_eq(&owner) => last.log.clone(),
                _ => Arc::new(Mutex::new(CompositionLog::new(pane.source.tool)?)),
            };
            Some((owner, pane.source.clone(), log))
        }) else {
            return false;
        };
        let Some((owner, source, log)) = job else {
            return true;
        };
        let (key, state) = (owner.clone(), log.clone());
        let result = cx
            .background_executor()
            .spawn(async move { compose(&source, &state, || key.strong_count() > 0) })
            .await
            .map_err(|_| ());
        view.update_in(cx, |ui, window, cx| {
            // 等待期间可能切换或重新关联会话，旧结果不得写到新会话。
            if !window.is_visible()
                || ui
                    .composition_pane()
                    .is_none_or(|pane| owner.as_ptr() != Arc::as_ptr(&pane.lifetime))
            {
                ui.agents.breakdown = None;
                return;
            }
            let same = ui.agents.breakdown.as_ref().is_some_and(|last| {
                last.owner.ptr_eq(&owner)
                    && match (&last.result, &result) {
                        (Ok(Some(old)), Ok(Some(new))) => Arc::ptr_eq(old, new),
                        (Ok(None), Ok(None)) | (Err(()), Err(())) => true,
                        _ => false,
                    }
            });
            if !same {
                ui.agents.breakdown = Some(Breakdown { owner, log, result });
                cx.notify();
            }
        })
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Tool, pricing::Pricing};
    use serde_json::json;
    use std::{fs::File, io::Write};

    const ID: &str = "018f0012-aaaa-4000-8181-0123456789ab";

    #[test]
    fn sampling_wakes_once_per_target_change() {
        let (first, second) = (Arc::new(()), Arc::new(()));
        let target = |owner: &Arc<()>, composition| {
            Some(Target {
                owner: Arc::downgrade(owner),
                composition,
            })
        };
        let mut last = None;
        assert!(!retarget(&mut last, None));
        assert!(retarget(&mut last, target(&first, false)));
        assert!(!retarget(&mut last, target(&first, false)));
        assert!(retarget(&mut last, target(&first, true)));
        assert!(retarget(&mut last, target(&second, true)));
        assert!(!retarget(&mut last, None));
        assert!(retarget(&mut last, target(&second, true)));
    }

    #[test]
    fn linked_codex_reuses_unchanged_totals_and_only_counts_complete_lines() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let path = root.join(format!("rollout-{ID}.jsonl"));
        let mut file = File::create(&path)?;
        writeln!(
            file,
            "{}",
            json!({"type":"session_meta","payload":{"id":ID,"cwd":root}})
        )?;
        writeln!(
            file,
            "{}",
            json!({"type":"turn_context","payload":{"model":"demo"}})
        )?;
        let event = json!({"type":"event_msg","payload":{"type":"token_count","info":{
            "total_token_usage":{"input_tokens":100,"cached_input_tokens":25,"output_tokens":4}
        }}});
        write!(file, "{event}")?;
        let source = discovery::locate(Tool::Codex, root, root, ID, || true)?;
        let sample1 = sample(&source, None, || true)?.unwrap();
        assert!(sample1.report().rows.is_empty());
        assert!(sample(&source, Some(&sample1), || true)?.is_none());
        writeln!(file, "\n{event}")?;
        let sample2 = sample(&source, Some(&sample1), || true)?.unwrap();
        let history = sample2.report();
        assert_eq!(history.rows["demo"], [75, 4, 25, 0]);
        assert_eq!(history.trend, [104]);
        assert_eq!(history.active_model, "demo");
        let pricing: Pricing = serde_json::from_value(json!({
            "demo":{"usd_e8":[100000000,200000000,100000000,0]}
        }))?;
        assert_eq!(pricing.usage_cost(&history.rows), (Some(10_800_000_000), 0));
        assert!(sample(&source, None, || false).is_err());
        writeln!(
            file,
            "{}",
            json!({"type":"session_meta","payload":{"id":"other"}})
        )?;
        assert!(sample(&source, None, || true).is_err());
        Ok(())
    }

    #[test]
    fn linked_claude_counts_usage_after_an_oversized_first_message() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut file = File::create(root.join(format!("{ID}.jsonl")))?;
        for row in [
            json!({"type":"attachment","cwd":root,"sessionId":ID}),
            json!({"type":"user","cwd":root,"sessionId":ID,
                "message":{"role":"user","content":"x".repeat(300 * 1024)}}),
            json!({"type":"assistant","cwd":root,"sessionId":ID,
            "message":{"role":"assistant","model":"unknown-rate","usage":{
                "input_tokens":123,"output_tokens":1
            }}}),
        ] {
            writeln!(file, "{row}")?;
        }
        let source = discovery::locate(Tool::Claude, root, root, ID, || true)?;
        let linked = sample(&source, None, || true)?.unwrap();
        assert_eq!(linked.report().rows.len(), 1);
        Ok(())
    }

    #[test]
    fn linked_claude_rejects_mixed_ids_and_wrong_directory() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let path = root.join(format!("{ID}.jsonl"));
        let mut file = File::create(&path)?;
        let reply = |id: &str| {
            json!({
                "type":"assistant", "cwd":root, "sessionId":id,
                "message":{"role":"assistant","model":"unknown-rate","usage":{
                    "input_tokens":123,"output_tokens":1
                }}
            })
        };
        writeln!(file, "{}", reply(ID))?;
        let source = discovery::locate(Tool::Claude, root, root, ID, || true)?;
        let sample1 = sample(&source, None, || true)?.unwrap();
        let history = sample1.report();
        assert_eq!(Pricing::default().usage_cost(&history.rows), (None, 1));
        let mut wrong = source.clone();
        wrong.cwd = root.join("elsewhere");
        assert!(sample(&wrong, Some(&sample1), || true).is_err());
        writeln!(file, "{}", reply("other"))?;
        assert!(sample(&source, Some(&sample1), || true).is_err());
        file.set_len(25 * 1024 * 1024)?;
        assert!(sample(&source, None, || true).is_err());
        Ok(())
    }
}
