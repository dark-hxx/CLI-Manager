//! 智能标题与用户别名独立。默认关闭；只在打开新会话正文或用户明确要求时工作。
mod panel;
mod request;
#[cfg(test)]
mod tests;

use super::{Entry, transcript};
use crate::{
    editor::provider::code::Code,
    find::Line,
    model::{Provider, Settings, Tool},
    provider::model_name,
    workspace::Workspace,
};
use gpui::{Context, prelude::*};
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::sync::Arc;

const LIMIT: usize = 4096;

#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Config {
    pub(crate) provider: Option<u64>,
    model: String,
    prompt: String,
    enabled_at: Option<i64>,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Generated {
    pub title: String,
    // 保留尝试过的首条输入摘要，避免打开失败或手动清除的会话时再次计费。
    fingerprint: String,
}

#[derive(Default)]
pub(super) struct State {
    prompt: Option<Code>,
    model: Option<Line>,
    editing: bool,
    choosing: bool,
    models: Option<Vec<String>>,
    pending: Option<(u64, Arc<()>)>,
}

impl State {
    pub(super) fn blur(&mut self) {
        self.editing = false;
        self.choosing = false;
        self.models = None;
        self.model = None;
    }
}

fn provider(prefs: &Settings) -> Option<&Provider> {
    let id = prefs.history_naming.provider?;
    prefs
        .providers
        .iter()
        .find(|p| p.id == id && prefs.provider_enabled(id))
}

fn available(p: &Provider, prefs: &Settings) -> bool {
    matches!(p.tool, Tool::Claude | Tool::Codex)
        && p.managed
            .as_ref()
            .is_some_and(|m| m.active_key().is_some() && m.check_endpoint().is_ok())
        && p.valid_for_storage(prefs)
}

fn valid_prompt(value: &str) -> bool {
    value.len() <= LIMIT && !value.contains('\0')
}

impl Settings {
    pub(crate) fn import_history_naming(
        &mut self,
        raw: &serde_json::Value,
        id: Option<u64>,
    ) -> Option<bool> {
        let model = raw["modelId"].as_str().unwrap_or_default().trim();
        let prompt = raw["customPrompt"].as_str().unwrap_or_default();
        if !valid_prompt(prompt) || !model.is_empty() && !model_name(model) {
            return None;
        }
        let enabled_at = if raw["enabled"].as_bool()? {
            let selected = self.providers.iter().find(|p| Some(p.id) == id)?;
            if !self.provider_enabled(selected.id) || !available(selected, self) || model.is_empty()
            {
                return None;
            }
            Some(raw["enabledAt"].as_i64().filter(|time| *time > 0)?)
        } else {
            None
        };
        self.history_naming = Config {
            provider: id,
            model: model.into(),
            prompt: prompt.into(),
            enabled_at,
        };
        Some(enabled_at.is_some())
    }
}

fn injected(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    let first = lower
        .lines()
        .next()
        .unwrap_or_default()
        .trim_start_matches('#')
        .trim_start();
    first.is_empty()
        || [
            "agents.md instructions for ",
            "base directory for this skill",
            "system prompt",
            "developer instructions",
        ]
        .iter()
        .any(|prefix| first.starts_with(prefix))
        || [
            "<system-reminder",
            "<codex_internal_context",
            "<session-context",
            "<skills_instructions",
            "<permissions instructions",
            "<environment_context",
            "<collaboration_mode",
            "<workflow-state:",
            "### available skills",
            "<tool_result",
            "<local-command-",
            "<command-name>",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
        || (first.starts_with("[image #") && first.ends_with(']') && !lower.contains('\n'))
}

fn input(entry: &Entry, since: Option<i64>, current: &impl Fn() -> bool) -> Option<String> {
    if entry.adapter == Some(super::adapters::Kind::Antigravity) {
        let data = super::adapters::read(entry, current).ok()?;
        return data
            .messages
            .into_iter()
            .find(|message| message.role == super::adapters::Role::User)
            .map(|message| message.text)
            .filter(|text| !injected(text))
            .map(|mut text| {
                text.truncate(text.floor_char_boundary(LIMIT));
                text
            });
    }
    let mut file = entry.file.open().ok()?;
    let mut created = None;
    let mut question = None;
    let limited = transcript::read_lines(&mut file, current, |_, line| {
        let Ok(record) = serde_json::from_slice::<serde_json::Value>(line) else {
            return true;
        };
        if since.is_some() && created.is_none() {
            created = record["timestamp"]
                .as_str()
                .and_then(|ts| ts.parse::<jiff::Timestamp>().ok())
                .map(|ts| ts.as_millisecond());
            // 不允许用修改时间或后续对话推测旧会话的创建时间。
            if created < since {
                return false;
            }
        }
        if let Some((true, mut value, _)) = transcript::dialogue(entry.tool, &record)
            && !injected(&value)
        {
            value.truncate(value.floor_char_boundary(LIMIT));
            question = Some(value);
            return false;
        }
        true
    })
    .ok()?;
    if limited {
        return None;
    }
    question
}

impl Workspace {
    pub(super) fn maybe_name_session(&mut self, cx: &mut Context<Self>) {
        if self.prefs.history_naming.enabled_at.is_some()
            && let Some(entry) = self.sessions.selected()
            && entry.native_source
            && entry
                .adapter
                .is_none_or(|kind| kind == super::adapters::Kind::Antigravity)
            && entry.parent_id.is_none()
            && self
                .prefs
                .history_notes
                .get(&entry.id)
                .is_none_or(|n| n.alias.is_empty() && n.generated.fingerprint.is_empty())
        {
            self.generate_title(entry.id, true, cx);
        }
    }

    pub(super) fn clear_title(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        if self
            .sessions
            .naming
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| *pending == id)
        {
            self.sessions.naming.pending = None;
        }
        self.update_note(id, |n| n.generated.title.clear(), cx);
    }

    pub(super) fn generate_title(&mut self, id: u64, auto: bool, cx: &mut Context<Self>) {
        let Some(entry) = self
            .sessions
            .entry(id)
            .filter(|e| {
                e.adapter
                    .is_none_or(|kind| kind == super::adapters::Kind::Antigravity)
            })
            .cloned()
        else {
            return;
        };
        if self.sessions.naming.pending.is_some() {
            if !auto {
                self.show(
                    self.t("正在生成标题，请稍候", "A title is being generated"),
                    cx,
                );
            }
            return;
        }
        let config = self.prefs.history_naming.clone();
        let Some(selected) = provider(&self.prefs)
            .filter(|p| {
                available(p, &self.prefs)
                    && model_name(&config.model)
                    && valid_prompt(&config.prompt)
            })
            .cloned()
        else {
            if !auto {
                self.show(
                    self.t(
                        "请在设置 → 历史会话中选择有效的供应商和模型",
                        "Choose a valid provider and model under Settings → Session history",
                    ),
                    cx,
                );
            }
            return;
        };
        if !self.provider_writable(cx) {
            return;
        }
        let since = if auto { config.enabled_at } else { None };
        let lifetime = Arc::new(());
        let token = Arc::downgrade(&lifetime);
        self.sessions.naming.pending = Some((id, lifetime));
        let check = token.clone();
        let task = cx.background_spawn(async move {
            let question = input(&entry, since, &|| check.strong_count() != 0);
            (entry, question)
        });
        cx.spawn(async move |this, cx| {
            let (entry, question) = task.await;
            if token.strong_count() == 0 {
                return;
            }
            let Some(question) = question else {
                let _ = this.update(cx, |ui, cx| {
                    ui.sessions.naming.pending = None;
                    if !auto {
                        ui.show(ui.t(
                            "未找到可用的首条用户消息，请刷新会话",
                            "No eligible first user message. Refresh history.",
                        ), cx);
                    }
                    cx.notify();
                });
                return;
            };
            let fingerprint: String = Sha1::digest(question.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            let reserved = this.update(cx, |ui, cx| {
                let already_named = ui.prefs.history_notes.get(&id).is_some_and(|note| {
                    !note.alias.is_empty() || note.generated.fingerprint == fingerprint
                });
                if ui.prefs.history_naming != config || ui.sessions.entry(id).is_none()
                    || auto && (ui.sessions.selected != Some(id) || already_named) {
                    ui.sessions.naming.pending = None;
                    if ui.sessions.selected != Some(id) && ui.sessions.transcript.ready() {
                        ui.maybe_name_session(cx);
                    }
                    cx.notify();
                    return false;
                }
                ui.prefs.history_notes.entry(id).or_default().generated.fingerprint = fingerprint;
                ui.save();
                true
            }).unwrap_or(false);
            if !reserved {
                return;
            }
            let check = token.clone();
            let task = cx.background_spawn(async move {
                let current = || check.strong_count() != 0;
                entry.file.open().ok()?;
                let title = request::send(&selected, &config, &question, &current)?;
                entry.file.open().ok()?;
                Some(title)
            });
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.strong_count() == 0 {
                    return;
                }
                ui.sessions.naming.pending = None;
                if let Some(title) = result && ui.sessions.entry(id).is_some() {
                    ui.prefs.history_notes.entry(id).or_default().generated.title = title;
                    ui.save();
                    ui.rebuild_history_rows();
                } else if !auto {
                    ui.show(ui.t(
                        "未生成标题，请检查供应商配置、连接或会话是否已更新",
                        "No title generated. Check the provider, connection or changes to the session.",
                    ), cx);
                }
                if ui.sessions.selected != Some(id) && ui.sessions.transcript.ready() {
                    ui.maybe_name_session(cx);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
