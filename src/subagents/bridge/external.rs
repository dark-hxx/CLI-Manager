//! Optional, writer-scoped relay. External events never acquire a PTY, a transcript
//! directory or the identity of a managed tab.
use super::*;
use std::collections::HashMap;
const RELAY: &str = ".external-hook";
const EXTERNAL: &str = "fardock-external-";

fn supported(tool: Tool) -> bool {
    matches!(tool, Tool::Claude | Tool::Codex | Tool::Kimi | Tool::Grok)
}
pub(super) fn destination(root: &Path, source: &str) -> Option<PathBuf> {
    if !Tool::CLIS
        .iter()
        .any(|t| supported(*t) && t.command() == source)
    {
        return None;
    }
    let marker = root.join(RELAY);
    crate::extensions::local_drive_metadata(&marker).filter(|m| m.is_file() && m.len() <= 64)?;
    let key = fs::read_to_string(marker).ok()?;
    scoped_inbox(&key, EXTERNAL)
}

struct Listener {
    dir: tempfile::TempDir,
    marker: PathBuf,
}
impl Listener {
    fn bind(root: &Path) -> std::io::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix(EXTERNAL)
            .rand_bytes(24)
            .tempdir()?;
        let marker = root.join(RELAY);
        let mut staged = tempfile::NamedTempFile::new_in(root)?;
        staged.write_all(
            dir.path()
                .file_name()
                .unwrap_or_default()
                .as_encoded_bytes(),
        )?;
        staged.persist(&marker)?;
        Ok(Self { dir, marker })
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        if fs::read_to_string(&self.marker).ok().as_deref()
            == self.dir.path().file_name().and_then(|n| n.to_str())
        {
            let _ = fs::remove_file(&self.marker);
        }
    }
}

#[derive(Default)]
struct Sessions {
    tasks: HashMap<(&'static str, String), Task>,
}
impl Sessions {
    fn accept(&mut self, e: &Signal) -> Option<(Tool, crate::settings::Event)> {
        let tool = e.source.filter(|&t| supported(t))?;
        if !e.valid() || matches!(e.kind, Kind::SubagentStart | Kind::SubagentStop) {
            return None;
        }
        let key = (tool.command(), e.parent.clone());
        if self.tasks.len() >= 128 && !self.tasks.contains_key(&key) {
            let oldest = self
                .tasks
                .iter()
                .min_by_key(|(_, task)| task.sent)
                .map(|(k, _)| k.clone())?;
            self.tasks.remove(&oldest);
        }
        Some((tool, self.tasks.entry(key).or_default().transition(e)?))
    }
}

impl Workspace {
    pub(crate) fn sync_external_hooks(&mut self, cx: &mut Context<Self>) {
        self.preferences.external_listener = None;
        if !self.workspace_writable() || !self.prefs.appearance.notifications.external {
            return;
        }
        let Ok(root) = crate::model::data_dir() else {
            return;
        };
        self.preferences.external_listener = Some(cx.spawn(async move |view, cx| {
            let listener = cx
                .background_executor()
                .spawn(async move { Listener::bind(&root) })
                .await;
            let Ok(listener) = listener else {
                let _ = view.update(cx, |ui, cx| {
                    ui.prefs.appearance.notifications.external = false;
                    ui.save();
                    ui.show(
                        ui.t(
                            "无法建立外部 Hook 通道，已关闭接收",
                            "External relay unavailable. Reception disabled.",
                        ),
                        cx,
                    );
                });
                return;
            };
            let mut sessions = Sessions::default();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(600))
                    .await;
                let path = listener.dir.path().to_owned();
                let events = cx
                    .background_executor()
                    .spawn(async move { Bridge::drain(&path) })
                    .await;
                if events.is_empty() {
                    continue;
                }
                if view
                    .update(cx, |ui, cx| {
                        for e in events {
                            if let Some((tool, event)) = sessions.accept(&e) {
                                ui.receive_notice(tool, event, true, cx);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
}

#[test]
fn external_relay_expires_and_is_not_a_managed_channel() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let path = root.path();
    assert!(destination(path, "claude").is_none());
    let relay = Listener::bind(path)?;
    for tool in ["pi", "agy", "opencode", "other"] {
        assert!(destination(path, tool).is_none());
    }
    assert_eq!(
        destination(path, "codex").as_deref(),
        Some(relay.dir.path())
    );
    let managed = Bridge::new()?;
    fs::write(path.join(RELAY), managed.key().unwrap())?;
    assert!(destination(path, "codex").is_none());
    let later = Listener::bind(path)?;
    drop(relay);
    assert_eq!(destination(path, "kimi").as_deref(), Some(later.dir.path()));
    drop(later);
    assert!(destination(path, "kimi").is_none());
    Ok(())
}
