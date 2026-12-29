//! 按 CLI 保存队列，启动时捕获已确认的目标；每个 PTY 有独立回环凭据和熔断状态。
mod server;
#[cfg(test)]
mod tests;
mod upstream;
use super::{Provider, Settings, Tool};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
pub(crate) use server::{Lease, live};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use upstream::Upstream;

// 仅本地 CLI → 本机中转直连；上游沿用注入前的项目代理和绕过规则。
pub(crate) fn bypass_loopback(env: &mut HashMap<String, String>) {
    let mut bypass = "127.0.0.1,localhost,::1".to_owned();
    let mut supplied = false;
    env.retain(|name, value| {
        if !name.eq_ignore_ascii_case("NO_PROXY") {
            return true;
        }
        supplied = true;
        bypass.push(',');
        bypass.push_str(value);
        false
    });
    if !supplied && let Ok(prev) = std::env::var("NO_PROXY").or_else(|_| std::env::var("no_proxy"))
    {
        bypass.push(',');
        bypass.push_str(&prev);
    }
    #[cfg(not(windows))]
    env.insert("no_proxy".into(), bypass.clone());
    env.insert("NO_PROXY".into(), bypass);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Mode {
    #[default]
    Off,
    Manual,
    Auto,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Queue {
    pub ids: Vec<u64>,
    pub mode: Mode,
    pub retries: u8,
    pub failures: u8,
    pub cooldown: u16,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            ids: vec![],
            mode: Mode::Off,
            retries: 2,
            failures: 3,
            cooldown: 60,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
struct Route {
    queue: Queue,
    approved: Option<[u8; 32]>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub(crate) struct Routes {
    codex: Route,
    claude: Route,
}

impl Routes {
    pub fn empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn contains(&self, id: u64) -> bool {
        self.codex.queue.ids.contains(&id) || self.claude.queue.ids.contains(&id)
    }
    fn get(&self, tool: Tool) -> &Route {
        if tool == Tool::Claude {
            &self.claude
        } else {
            &self.codex
        }
    }
}

impl Queue {
    fn valid(&self, prefs: &Settings, tool: Tool) -> bool {
        matches!(tool, Tool::Claude | Tool::Codex)
            && self.ids.len() <= 8
            && self.ids.len()
                >= match self.mode {
                    Mode::Off => 0,
                    Mode::Manual => 1,
                    Mode::Auto => 2,
                }
            && (1..=5).contains(&self.retries)
            && (1..=10).contains(&self.failures)
            && (10..=300).contains(&self.cooldown)
            && self.ids.iter().enumerate().all(|(i, id)| {
                !self.ids[..i].contains(id)
                    && prefs.can_route(tool, *id)
                    && prefs
                        .providers
                        .iter()
                        .any(|p| p.id == *id && p.managed.is_some())
            })
    }

    fn fingerprint(&self, prefs: &Settings) -> Option<[u8; 32]> {
        if self.mode == Mode::Off {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update([self.mode as u8]);
        let active = if self.mode == Mode::Manual {
            self.ids.get(..1)?
        } else {
            &self.ids
        };
        for id in active {
            let item = prefs.providers.iter().find(|p| p.id == *id)?;
            let m = item.managed.as_ref()?;
            hash.update(id.to_le_bytes());
            hash.update(m.base_url.as_bytes());
            hash.update([0, m.full_url as u8]);
        }
        Some(hash.finalize().into())
    }
}

impl Settings {
    pub(crate) fn relay(&self, tool: Tool) -> &Queue {
        &self.routes.get(tool).queue
    }

    pub(crate) fn relay_approved(&self, tool: Tool) -> bool {
        let route = self.routes.get(tool);
        route.approved.is_some() && route.approved == route.queue.fingerprint(self)
    }

    pub(crate) fn set_relay(&mut self, tool: Tool, queue: Queue) -> bool {
        if !queue.valid(self, tool) {
            return false;
        }
        let route = Route {
            approved: queue.fingerprint(self),
            queue,
        };
        match tool {
            Tool::Claude => self.routes.claude = route,
            Tool::Codex => self.routes.codex = route,
            _ => return false,
        }
        true
    }
    pub(crate) fn valid_relays(&self) -> bool {
        [Tool::Codex, Tool::Claude].into_iter().all(|tool| {
            let route = self.routes.get(tool);
            route.queue.valid(self, tool)
                && (route.queue.mode != Mode::Off) == route.approved.is_some()
        })
    }
}

pub(super) struct Snapshot {
    queue: Queue,
    targets: Vec<Provider>,
    approved: bool,
}

impl Snapshot {
    pub(super) fn capture(item: &Provider, prefs: &Settings) -> Option<Self> {
        let route = prefs.routes.get(item.tool);
        let queue = &route.queue;
        if queue.mode == Mode::Off || queue.ids.first() != Some(&item.id) {
            return None;
        }
        let approved = prefs.relay_approved(item.tool);
        let count = if queue.mode == Mode::Manual {
            1
        } else {
            queue.ids.len()
        };
        let targets = queue
            .ids
            .iter()
            .take(count)
            .filter_map(|id| {
                let mut p = prefs
                    .providers
                    .iter()
                    .find(|p| p.id == *id && p.tool == item.tool && prefs.provider_enabled(*id))?
                    .clone();
                p.managed.as_mut()?.keys.retain(|k| k.active && k.enabled);
                Some(p)
            })
            .collect();
        Some(Self {
            queue: queue.clone(),
            targets,
            approved,
        })
    }

    pub(super) fn start(
        &self,
        tool: Tool,
        common: &str,
        lang: super::Language,
        env: &HashMap<String, String>,
    ) -> Result<Lease> {
        ensure!(
            self.approved
                && self.targets.len()
                    == if self.queue.mode == Mode::Manual {
                        1
                    } else {
                        self.queue.ids.len()
                    },
            lang.t(
                "中转目标已变化，请在供应商 → 路由关闭后重新确认队列",
                "Relay targets changed. Disable and confirm the queue again in Providers → Routing."
            )
        );
        let targets = self
            .targets
            .iter()
            .map(|p| Upstream::new(p, common, lang))
            .collect::<Result<Vec<_>>>()
            .ok()
            .context(lang.t(
                "中转队列中的供应商未就绪，请检查地址、密钥和请求头",
                "Check relay provider addresses, keys and headers",
            ))?;
        server::start(tool, self.queue.clone(), targets, env)
            .ok()
            .context(lang.t(
                "无法启动本机中转，请检查出站代理和回环网络",
                "Cannot start relay. Check proxy settings and loopback access.",
            ))
    }
}
