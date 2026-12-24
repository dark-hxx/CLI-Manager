//! Accepted managed Hook transitions only. The bridge has already validated the
//! session, tool and order and suppressed duplicates *per terminal*. Two terminals
//! may legitimately finish in the same poll; never debounce across the workspace.
use super::{AGENT_ACTIVITY, Panel, Status};
use crate::settings::Event;
use std::collections::VecDeque;

pub(crate) const AGENT: &str = "events.agent.v1";
const CAPACITY: usize = 32;

/// A bounded in-memory tail, not a replay API. Each process starts at the current
/// cursor on launch or grant. Never put the host-wide counter on the wire.
#[derive(Clone, Default)]
pub(super) struct Journal {
    cursor: u64,
    // No replay across stop, restart or reauthorization, even when another subscriber is active.
    subscribers: std::collections::BTreeMap<String, (u32, u64)>,
    tail: VecDeque<&'static str>,
}

#[derive(serde::Serialize)]
pub(super) struct Batch {
    pub events: Vec<&'static str>,
    pub dropped: u64,
}

impl Journal {
    fn record(&mut self, event: Event) {
        let name = match event {
            Event::SessionStart => "sessionStart",
            Event::Running => "running",
            Event::Waiting => "waiting",
            Event::Question => "question",
            Event::Reminder => "reminder",
            Event::Finished => "finished",
            Event::Failure => "failure",
            Event::Interrupted => "interrupted",
            Event::Started | Event::Failed | Event::Exited(_) => return,
        };
        if self.tail.len() == CAPACITY {
            self.tail.pop_front();
        }
        self.tail.push_back(name);
        self.cursor += 1;
    }

    pub(super) fn cursor(&self) -> u64 {
        self.cursor
    }

    pub(super) fn since(&self, cursor: u64) -> Batch {
        let pending = self.cursor.saturating_sub(cursor);
        let retained = pending.min(self.tail.len() as u64) as usize;
        Batch {
            events: self
                .tail
                .range(self.tail.len() - retained..)
                .copied()
                .collect(),
            dropped: pending - retained as u64,
        }
    }
}

impl Journal {
    pub(super) fn sync(&mut self, items: &[super::Item]) {
        let mut previous = std::mem::take(&mut self.subscribers);
        for item in items {
            if let Status::Running(pid) = item.status
                && item.enabled
                && item.manifest.requests(AGENT)
                && item
                    .values
                    .get(AGENT_ACTIVITY)
                    .and_then(serde_json::Value::as_bool)
                    == Some(true)
            {
                let id = &item.manifest.id;
                let start = previous
                    .remove(id)
                    .filter(|(p, _)| *p == pid)
                    .map_or(self.cursor, |(_, cursor)| cursor);
                self.subscribers.insert(id.clone(), (pid, start));
            }
        }
        if self.subscribers.is_empty() {
            self.tail.clear();
        }
    }
    pub(super) fn pending(&self, id: &str, pid: u32, since: u64) -> Option<Batch> {
        let &(subscriber, start) = self.subscribers.get(id)?;
        (pid == subscriber && self.cursor > since.max(start)).then(|| self.since(since.max(start)))
    }
}

impl Panel {
    pub(crate) fn record_agent_event(&mut self, event: Event) {
        if !self.events.subscribers.is_empty() {
            self.events.record(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_short_turns_and_independent_subscriber_boundaries() {
        let mut journal = Journal::default();
        for event in [Event::SessionStart, Event::Running, Event::Waiting] {
            journal.record(event);
        }
        let later = journal.cursor();
        for event in [Event::Running, Event::Finished, Event::Finished] {
            journal.record(event);
        }
        let snapshot = journal.clone();
        journal.record(Event::Failure);
        assert_eq!(
            serde_json::to_value(snapshot.since(0)).unwrap(),
            json!({"events":["sessionStart","running","waiting","running","finished","finished"],"dropped":0})
        );
        assert_eq!(
            snapshot.since(later).events,
            ["running", "finished", "finished"]
        );
        assert_eq!(journal.since(snapshot.cursor()).events, ["failure"]);
        assert!(journal.since(journal.cursor()).events.is_empty());
        assert!(snapshot.since(journal.cursor()).events.is_empty());
    }

    #[test]
    fn overflow_counts_only_the_subscribers_missing_suffix() {
        let mut journal = Journal::default();
        for _ in 0..CAPACITY + 8 {
            journal.record(Event::Question);
        }
        let grant = journal.cursor();
        for _ in 0..CAPACITY + 2 {
            journal.record(Event::Reminder);
        }
        journal.record(Event::Interrupted);
        let batch = journal.since(grant);
        assert_eq!(batch.dropped, 3);
        assert_eq!(batch.events.len(), CAPACITY);
        assert_eq!(batch.events.last(), Some(&"interrupted"));
        assert!(!batch.events.contains(&"question"));
    }

    #[test]
    fn no_capture_for_stopped_legacy_or_unapproved_plugins() {
        let mut panel = Panel::default();
        panel.items.push(super::super::Item {
            origin: super::super::trust::Origin::Developer,
            manifest: serde_json::from_value(json!({
                "id":"test.events","name":"Test","version":"1.0.0","apiVersion":1,
                "type":"native","target":"windows-x64","entry":"bin/plugin.exe",
                "permissions":["agent.activity"],"optional":[AGENT],
                "files":{"bin/plugin.exe":"0".repeat(64)}
            }))
            .unwrap(),
            enabled: true,
            status: Status::Running(1),
            values: Default::default(),
            previous: None,
            startup_ms: None,
            log: vec![],
            usage: None,
        });
        panel.events.sync(&panel.items);
        panel.record_agent_event(Event::Running);
        panel.items[0]
            .values
            .insert(AGENT_ACTIVITY.into(), json!(true));
        panel.items[0].status = Status::Ready;
        panel.events.sync(&panel.items);
        panel.record_agent_event(Event::Waiting);
        panel.items[0].status = Status::Running(2);
        for event in [
            Event::Started,
            Event::Failed,
            Event::Exited(Some(1)),
            Event::Question,
        ] {
            panel.events.sync(&panel.items);
            panel.record_agent_event(event);
        }
        assert_eq!(
            panel.events.pending("test.events", 2, 0).unwrap().events,
            ["question"]
        );
        assert!(panel.events.pending("test.events", 1, 0).is_none());
        panel.items[0].manifest.optional.clear();
        panel.events.sync(&panel.items);
        panel.record_agent_event(Event::Failure);
        assert!(panel.events.since(0).events.is_empty());
        assert_eq!(panel.events.cursor(), 1);
    }
}
