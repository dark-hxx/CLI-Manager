//! Target credentials never enter the preferences document as clear text.
use super::*;
use crate::provider::platform::{protect, unprotect};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    collections::BTreeMap,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
        mpsc::{SyncSender, sync_channel},
    },
};
use zeroize::{Zeroize, Zeroizing};

mod delivery;
mod view;
pub(crate) use view::HookEditor;

const LIMIT: usize = 20;
const EVENTS: [(&str, &str, &str, &str); 6] = [
    ("SessionStart", "会话开始", "Session Start", "🟢"),
    ("UserPromptSubmit", "提交请求", "Prompt Submit", "▶️"),
    ("Notification", "需要关注", "Attention", "🔔"),
    ("Stop", "任务完成", "Finished", "✅"),
    ("StopFailure", "任务失败", "Failed", "❌"),
    ("PermissionRequest", "待审批", "Approval", "🔐"),
];
fn event_index(event: &str) -> Option<usize> {
    match event {
        "sessionStart" | "started" => Some(0),
        "running" => Some(1),
        "attention" => Some(2),
        "finished" => Some(3),
        "failure" => Some(4),
        "waiting" => Some(5),
        _ => EVENTS.iter().position(|e| e.0 == event),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum Provider {
    #[default]
    DingTalk,
    Feishu,
    WeCom,
    Bark,
    PushPlus,
    WxPusher,
    ServerChan,
    Telegram,
    Ntfy,
    Gotify,
    Custom,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Targets {
    enabled: bool,
    items: Vec<Target>,
}
impl Default for Targets {
    fn default() -> Self {
        Self {
            enabled: true,
            items: Vec::new(),
        }
    }
}
impl std::fmt::Debug for Targets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Targets")
            .field("enabled", &self.enabled)
            .field("count", &self.items.len())
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Target {
    id: String,
    name: String,
    provider: Provider,
    enabled: bool,
    events: [bool; 6],
    sealed: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Config(BTreeMap<String, String>);
impl Drop for Config {
    fn drop(&mut self) {
        for value in self.0.values_mut() {
            value.zeroize();
        }
    }
}
impl Config {
    fn get(&self, key: &str) -> &str {
        self.0.get(key).map(|s| s.trim()).unwrap_or_default()
    }
    fn set(&mut self, key: &str, value: &str) {
        let s = self.0.entry(key.to_owned()).or_default();
        s.zeroize();
        s.push_str(value);
    }
}

impl Target {
    fn seal(&mut self, config: &Config) -> Option<()> {
        let raw = Zeroizing::new(
            serde_json::to_string(&("CLI-Manager/Hook/v1", &self.id, self.provider, config))
                .ok()?,
        );
        if raw.len() > 32768 {
            return None;
        }
        self.sealed = STANDARD.encode(protect(&raw).ok()?);
        Some(())
    }

    fn open(&self) -> Option<Config> {
        let raw = unprotect(&STANDARD.decode(&self.sealed).ok()?).ok()?;
        let (tag, id, provider, config): (String, String, Provider, Config) =
            serde_json::from_str(&raw).ok()?;
        (matches!(tag.as_str(), "CLI-Manager/Hook/v1" | "FarDock/Hook/v1")
            && id == self.id
            && provider == self.provider)
            .then_some(config)
    }
}

static GENERATION: AtomicU64 = AtomicU64::new(0);
struct Job {
    target: Target,
    source: &'static str,
    event: usize,
    project: String,
    generation: u64,
}
impl Job {
    fn current(&self) -> bool {
        self.generation == GENERATION.load(Ordering::Relaxed)
    }
}

impl Targets {
    pub(crate) fn import_legacy(&mut self, data: &serde_json::Value) -> usize {
        if let Some(value) = data["thirdPartyHookNotificationsEnabled"].as_bool() {
            self.enabled = value;
        }
        let mut skipped = 0;
        for item in data["thirdPartyHookTargets"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(id) = item["id"].as_str() else {
                skipped += 1;
                continue;
            };
            if self.items.iter().any(|existing| existing.id == id) {
                continue;
            }
            let Some(provider) = serde_json::from_value(item["provider"].clone()).ok() else {
                skipped += 1;
                continue;
            };
            let mut config = Config::default();
            if let Some(values) = item["config"].as_object() {
                for (key, value) in values {
                    config.set(
                        key,
                        &value
                            .as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.to_string()),
                    );
                }
            }
            let mut target = Target {
                id: id.into(),
                provider,
                name: item["name"].as_str().unwrap_or_default().trim().into(),
                events: std::array::from_fn(|i| {
                    item["events"][EVENTS[i].0].as_bool().unwrap_or(i >= 2)
                }),
                enabled: item["enabled"].as_bool().unwrap_or(false),
                sealed: String::new(),
            };
            if self.items.len() >= LIMIT
                || !delivery::valid(&config, provider)
                || target.seal(&config).is_none()
            {
                skipped += 1;
                continue;
            }
            self.items.push(target);
            if !self.valid() {
                self.items.pop();
                skipped += 1;
            }
        }
        skipped
    }

    pub(crate) fn valid(&self) -> bool {
        self.items.len() <= LIMIT
            && self.items.iter().enumerate().all(|(i, t)| {
                uuid::Uuid::parse_str(&t.id).is_ok()
                    && !self.items[..i].iter().any(|other| other.id == t.id)
                    && !t.name.trim().is_empty()
                    && t.name.chars().count() <= 80
                    && !t.name.chars().any(char::is_control)
                    && (1..=46000).contains(&t.sealed.len())
            })
    }

    fn jobs(&self, event: &str, cli: &str, project: &str) -> Vec<Job> {
        if !self.enabled || self.items.is_empty() {
            return vec![];
        }
        let Some(event) = event_index(event) else {
            return vec![];
        };
        let source = match cli.to_ascii_lowercase().as_str() {
            "claude" | "claude code" => "Claude",
            "codex" => "Codex",
            "kimi" | "kimi code" => "Kimi",
            "pi" | "pi coding agent" if event == 3 => "Pi",
            "grok" | "grok build" => "Grok",
            _ => return vec![],
        };
        self.items
            .iter()
            .filter(|t| t.enabled && t.events[event])
            .map(|t| Job {
                target: t.clone(),
                source,
                event,
                project: project.to_owned(),
                generation: GENERATION.load(Ordering::Relaxed),
            })
            .collect()
    }

    pub(crate) fn dispatch(&self, event: &str, cli: &str, project: &str) {
        static SENDER: OnceLock<SyncSender<Job>> = OnceLock::new();
        for job in self.jobs(event, cli, project) {
            let queue = SENDER.get_or_init(|| {
                let (tx, rx) = sync_channel::<Job>(80);
                let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
                for i in 0..4 {
                    let worker = rx.clone();
                    let _ = std::thread::Builder::new()
                        .name(format!("hook-send-{i}"))
                        .spawn(move || {
                            loop {
                                let Ok(job) =
                                    worker.lock().unwrap_or_else(|p| p.into_inner()).recv()
                                else {
                                    break;
                                };
                                if job.current() {
                                    let _ = delivery::send(
                                        &job.target,
                                        job.source,
                                        job.event,
                                        &job.project,
                                        &|| job.current(),
                                    );
                                }
                            }
                        });
                }
                tx
            });
            if queue.try_send(job).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Targets {
        Targets {
            enabled: true,
            items: vec![Target {
                id: uuid::Uuid::new_v4().to_string(),
                name: "test".into(),
                enabled: true,
                provider: Provider::Custom,
                events: [false, false, true, true, true, true],
                sealed: "mock".into(),
            }],
        }
    }
    #[test]
    fn delivery_scope_is_distinct_from_local_alerts() {
        let mut targets = fixture();
        assert!(targets.valid());
        assert_eq!(targets.jobs("waiting", "Codex", "demo")[0].event, 5);
        assert_eq!(targets.jobs("Stop", "Pi", "demo").len(), 1);
        for tool in [Tool::Pi, Tool::Grok, Tool::Claude, Tool::Kimi, Tool::Codex] {
            assert_eq!(targets.jobs("Stop", tool.label(), "demo").len(), 1);
        }
        for (e, s) in [
            ("Stop", "Antigravity"),
            ("failure", "Pi"),
            ("running", "Claude"),
            ("subagent", "Claude"),
            ("Stop", "C:/user"),
        ] {
            assert!(targets.jobs(e, s, "demo").is_empty());
        }
        targets.enabled = false;
        assert!(targets.jobs("Stop", "Codex", "demo").is_empty());
        targets.items.push(targets.items[0].clone());
        assert!(!targets.valid());
    }

    #[test]
    #[cfg(any(windows, target_os = "macos"))]
    #[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
    fn encrypted_roundtrip_binds_target_and_provider() {
        let mut t = fixture();
        let mut cfg = Config::default();
        cfg.set("url", "https://example.invalid/test-secret");
        t.items[0].seal(&cfg).unwrap();
        let saved = serde_json::to_string(&t).unwrap();
        assert!(!saved.contains("test-secret"));
        let mut t: Targets = serde_json::from_str(&saved).unwrap();
        assert_eq!(t.items[0].open().unwrap().get("url"), cfg.get("url"));
        let legacy =
            serde_json::to_string(&("FarDock/Hook/v1", &t.items[0].id, t.items[0].provider, &cfg))
                .unwrap();
        t.items[0].sealed = STANDARD.encode(protect(&legacy).unwrap());
        assert_eq!(t.items[0].open().unwrap().get("url"), cfg.get("url"));
        t.items[0].provider = Provider::WeCom;
        assert!(t.items[0].open().is_none());
    }
}
