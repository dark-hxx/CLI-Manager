//! 只在托管 Codex 收件箱的后台任务中查目标，不采用 Hook 载荷中的路径或状态。
use super::{Kind, Signal, Task};
use crate::{
    model::{Language, Tool, cli_home},
    settings::Event,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Status {
    Active,
    Unknown,
    Paused,
    Blocked,
    Budget,
    Usage,
    Complete,
}

#[derive(Debug, PartialEq, Eq, Clone)]
pub(super) struct Goal {
    id: String,
    status: Status,
}

impl Goal {
    fn parse(id: String, status: &str) -> Option<Self> {
        let status = match status
            .trim()
            .replace(['_', '-'], "")
            .to_ascii_lowercase()
            .as_str()
        {
            "none" => return None,
            "active" => Status::Active,
            "complete" => Status::Complete,
            "paused" => Status::Paused,
            "blocked" => Status::Blocked,
            "budgetlimited" => Status::Budget,
            "usagelimited" => Status::Usage,
            _ => Status::Unknown,
        };
        if id.len() > 256
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Some(Self::unknown());
        }
        Some(Self { id, status })
    }
    fn unknown() -> Self {
        Self {
            id: String::new(),
            status: Status::Unknown,
        }
    }
}

impl Task {
    pub(super) fn goal_stop(&mut self, goal: &Goal, sent: u64) -> Option<Event> {
        self.sent = sent;
        self.children.clear();
        let (phase, notice) = match goal.status {
            Status::Active | Status::Unknown => {
                self.phase = Some(Kind::UserPromptSubmit);
                return None;
            }
            Status::Paused | Status::Blocked => (Kind::Notification, Event::Reminder),
            Status::Budget | Status::Usage => (Kind::StopFailure, Event::Failure),
            Status::Complete => (Kind::Stop, Event::Finished),
        };
        self.phase = Some(phase);
        // Task already scopes the cache to the launching tab and parent session.
        self.seen_goals
            .retain(|(_, at)| sent.saturating_sub(*at) <= 30 * 60 * 1_000_000);
        if self.seen_goals.iter().any(|(key, _)| key == goal) {
            return None;
        }
        if self.seen_goals.len() >= 64 {
            self.seen_goals.remove(0);
        }
        self.seen_goals.push((goal.clone(), sent));
        Some(notice)
    }
}

pub(crate) struct Store {
    home: PathBuf,
    sqlite: Option<PathBuf>,
}

impl Store {
    pub(crate) fn for_launch(home: Option<&Path>, env: &str, lang: Language) -> Option<Self> {
        let vars = crate::terminal::parse_env(env, lang).ok()?;
        let project = |key: &str| {
            vars.iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| PathBuf::from(v))
        };
        let home = project("CODEX_HOME").or_else(|| cli_home::config_dir(Tool::Codex, home))?;
        let sqlite = project("CODEX_SQLITE_HOME")
            .or_else(|| std::env::var_os("CODEX_SQLITE_HOME").map(PathBuf::from));
        Some(Self { home, sqlite })
    }

    fn configured(&self) -> Option<PathBuf> {
        let path = self.home.join("config.toml");
        let meta = crate::extensions::local_drive_metadata(&path)?;
        if !meta.is_file() || meta.len() > 512 * 1024 {
            return None;
        }
        let mut config = String::new();
        super::open_regular(&path)
            .ok()?
            .take(512 * 1024)
            .read_to_string(&mut config)
            .ok()?;
        let value = toml::from_str::<toml::Table>(&config).ok()?;
        let root = value.get("sqlite_home")?.as_str()?.trim();
        (!root.is_empty()).then(|| self.home.join(root))
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn lookup(&self, thread: &str) -> Option<Goal> {
        let configured = self.sqlite.clone().or_else(|| self.configured());
        for root in configured.iter().chain([&self.home]) {
            if !root.is_absolute() || !crate::model::cli_home::readable(root) {
                continue;
            }
            for rel in [
                "sqlite/goals_1.sqlite",
                "goals_1.sqlite",
                "sqlite/state_5.sqlite",
                "state_5.sqlite",
            ] {
                let path = root.join(rel);
                if crate::extensions::local_drive_metadata(&path).is_none() {
                    continue;
                }
                return match crate::session_history::codex_goal_row(&path, thread) {
                    Ok(Some((id, status))) => Goal::parse(id, &status),
                    Ok(None) => None,
                    Err(_) => Some(Goal::unknown()),
                };
            }
        }
        // Older CLI versions without a goal database still emit ordinary Stop.
        None
    }

    pub(super) fn enrich(&self, events: &mut [Signal]) {
        #[cfg(any(windows, target_os = "macos"))]
        for event in events {
            if event.kind == Kind::Stop && matches!(event.source, None | Some(Tool::Codex)) {
                event.goal = self.lookup(&event.parent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn managed_stop_uses_launch_home_not_payload_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("codex");
        let root = home.join("data");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(home.join("config.toml"), "sqlite_home = 'data'").unwrap();
        let store = Store { home, sqlite: None };
        let mut event=Signal::primary(Some(Tool::Codex),br#"{"hook_event_name":"Stop","session_id":"018f0012-aaaa-4000-8181-0123456789ab","goalStatus":"complete","goalId":"payload-secret"}"#).unwrap();
        assert_eq!(store.configured(), Some(root.clone()));
        store.enrich(std::slice::from_mut(&mut event));
        assert!(event.goal.is_none());
        std::fs::write(root.join("goals_1.sqlite"), b"invalid database").unwrap();
        store.enrich(std::slice::from_mut(&mut event));
        assert_eq!(event.goal, Some(Goal::unknown()));
        assert!(!serde_json::to_string(&event).unwrap().contains("goal"));
        assert!(Task::default().transition(&event).is_none());
    }

    #[test]
    fn goal_notices_are_scoped_by_status_turn_and_ttl() {
        let mut task = Task::default();
        let mut signal = Signal::primary(
            Some(Tool::Codex),
            br#"{"hook_event_name":"Stop","session_id":"018f0012-aaaa-4000-8181-0123456789ab"}"#,
        )
        .unwrap();
        let mut step = |kind, status: &str, ms: u64| {
            signal.kind = kind;
            signal.sent += ms * 1000;
            signal.goal = Goal::parse("goal.1".into(), status);
            task.transition(&signal)
        };
        assert!(step(Kind::Stop, "active", 1).is_none());
        assert!(step(Kind::Stop, "unknown", 1).is_none());
        assert!(matches!(
            step(Kind::Stop, "paused", 1),
            Some(Event::Reminder)
        ));
        assert!(step(Kind::Stop, "paused", 3000).is_none());
        assert!(matches!(
            step(Kind::Stop, "blocked", 1),
            Some(Event::Reminder)
        ));
        assert!(matches!(
            step(Kind::Stop, "budget_limited", 1),
            Some(Event::Failure)
        ));
        assert!(matches!(
            step(Kind::Stop, "usageLimited", 1),
            Some(Event::Failure)
        ));
        assert!(matches!(
            step(Kind::Stop, "complete", 1),
            Some(Event::Finished)
        ));
        assert!(step(Kind::Stop, "complete", 3000).is_none());
        assert!(matches!(
            step(Kind::Stop, "complete", 1_800_001),
            Some(Event::Finished)
        ));
        step(Kind::UserPromptSubmit, "none", 1);
        assert!(matches!(
            step(Kind::Stop, "complete", 1),
            Some(Event::Finished)
        ));
        assert!(matches!(
            step(Kind::Stop, "none", 3000),
            Some(Event::Finished)
        ));
    }
}
