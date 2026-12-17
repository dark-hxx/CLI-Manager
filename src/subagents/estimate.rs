//! 只跟随已经定位的主转录，不为估算另扫目录、不根据工作目录推断会话。
use super::{Pane, Source, Workspace, discovery};
use crate::{session_history, session_history::DailyReport as History};
use gpui::{Context, Window};
use std::{
    fs::File,
    io::{self, Read, Seek},
    sync::{Arc, Weak},
    time::{Duration, SystemTime},
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: SystemTime,
}

impl Stamp {
    fn read(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
        })
    }
}

pub(super) struct Estimate {
    owner: Weak<()>,
    stamp: Stamp,
    usage: History,
}

// Ok(None) 仅表示可沿用上次结果；文件失效、超限或正在被替换时必须清除。
fn sample(
    source: &Source,
    cached: Option<Stamp>,
    current: impl Fn() -> bool,
) -> io::Result<Option<(Stamp, History)>> {
    if !current() || !session_history::valid_id(&source.parent) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut file = discovery::verified_parent(source)?;
    let stamp = Stamp::read(&file)?;
    if cached == Some(stamp) {
        return Ok(None);
    }
    if stamp.len > session_history::USAGE_FILE_LIMIT || !current() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // 校验、读取使用同一句柄。必须从头累积，不能把截取的尾部误当作整段会话。
    file.rewind()?;
    let mut data = Vec::with_capacity(stamp.len as usize);
    (&mut file).take(stamp.len).read_to_end(&mut data)?;
    if data.len() as u64 != stamp.len || Stamp::read(&file)? != stamp {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let usage = session_history::linked_usage(source.tool, &source.parent, &data, &current)
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(Some((stamp, usage)))
}

impl Workspace {
    pub(crate) fn refresh_linked_estimate(&self) {
        if let Some(sender) = &self.agents.refresh {
            let _ = sender.try_send(());
        }
    }

    fn estimate_pane(&self) -> Option<&Pane> {
        let usage_card = self.page == crate::workspace::Page::Desk
            && self.is_stats_open()
            && self.preferences.side_view == crate::settings::SideView::Stats
            && self.prefs.appearance.sidebar.shows_usage();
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
        (estimate.owner.as_ptr() == Arc::as_ptr(&pane.lifetime)).then_some(&estimate.usage)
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
                        .map(|last| last.stamp);
                    Some((owner, pane.source.clone(), cached))
                }) else {
                    break;
                };
                let Some((owner, source, cached)) = job else {
                    continue;
                };
                let key = owner.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { sample(&source, cached, || key.strong_count() > 0) })
                    .await;
                if view
                    .update_in(cx, |ui, window, cx| {
                        // 相同标签也可重新关联，旧任务绝不能写到新主会话。
                        if !window.is_visible()
                            || ui
                                .estimate_pane()
                                .is_none_or(|pane| owner.as_ptr() != Arc::as_ptr(&pane.lifetime))
                        {
                            if ui.agents.estimate.take().is_some() {
                                cx.notify();
                            }
                            return;
                        }
                        match result {
                            Ok(None) => return,
                            Ok(Some((stamp, usage))) => {
                                ui.agents.estimate = Some(Estimate {
                                    owner,
                                    stamp,
                                    usage,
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
                {
                    break;
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{model::Tool, pricing::Pricing};
    use serde_json::json;
    use std::io::Write;

    const ID: &str = "018f0012-aaaa-4000-8181-0123456789ab";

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
        let (stamp, history) = sample(&source, None, || true)?.unwrap();
        assert!(history.rows.is_empty());
        assert!(sample(&source, Some(stamp), || true)?.is_none());
        writeln!(file, "\n{event}")?;
        let (_, history) = sample(&source, Some(stamp), || true)?.unwrap();
        assert_eq!(history.rows["demo"], [75, 4, 25, 0]);
        assert_eq!(history.trend, [104]);
        assert_eq!(history.active_model, "demo");
        let pricing: Pricing = serde_json::from_value(json!({
            "demo":{"usd_e8":[100000000,200000000,100000000,0]}
        }))?;
        assert_eq!(
            pricing.usage_cost(&history.rows),
            (Some("0.000108".into()), 0)
        );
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
    fn linked_claude_rejects_mixed_ids_wrong_directory_and_oversize() -> anyhow::Result<()> {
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
        let (stamp, history) = sample(&source, None, || true)?.unwrap();
        assert_eq!(Pricing::default().usage_cost(&history.rows), (None, 1));
        let mut wrong = source.clone();
        wrong.cwd = root.join("elsewhere");
        assert!(sample(&wrong, Some(stamp), || true).is_err());
        writeln!(file, "{}", reply("other"))?;
        assert!(sample(&source, Some(stamp), || true).is_err());
        file.set_len(session_history::USAGE_FILE_LIMIT + 1)?;
        assert!(sample(&source, None, || true).is_err());
        Ok(())
    }
}
