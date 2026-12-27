//! Single response to a user command, never an unsolicited sidecar message.
//! No executable targets on this wire; even QR payloads are only displayed.
use super::contributions::label;
use anyhow::{Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::path::PathBuf;

pub(super) const CAPABILITY: &str = "host.services.v1";

#[derive(Deserialize)]
#[serde(tag = "service", rename_all = "camelCase", deny_unknown_fields)]
enum Request {
    Menu {},
    Settings {},
    Storage {},
    Copy { text: String },
    Panel(Box<PanelSpec>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PanelSpec {
    pub title: String,
    pub body: String,
    pub qr: Option<String>,
    pub actions: Vec<PanelAction>,
    pub live: Option<Live>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PanelAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub paste: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Live {
    #[serde(default)]
    pub bound_projects: Vec<u64>,
    #[serde(default)]
    pub busy: bool,
    #[serde(default)]
    pub controls: Vec<Control>,
    pub poll: Option<String>,
    pub expires_at: Option<u64>,
    pub dashboard: Option<Dashboard>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Dashboard {
    pub sections: Vec<Section>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(super) enum Side {
    Left,
    Right,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Section {
    pub side: Side,
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub qr: bool,
    pub details: Option<Details>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Details {
    pub rows: Vec<InfoRow>,
    pub menu: Vec<String>,
    pub primary: Option<String>,
    pub project: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InfoRow {
    pub label: String,
    pub value: String,
    pub action: Option<String>,
    pub copy: bool,
}

impl Live {
    pub(super) fn uses_rows(&self) -> bool {
        self.dashboard.as_ref().is_some_and(|d| d.sections.iter().any(|s| s.details.is_some()))
            || self.controls.iter().any(|c| matches!(c, Control::Choice { options, .. } if options.iter().any(|o| o.detail.is_some())))
    }
}

impl Section {
    fn valid_details(&self, actions: &[PanelAction]) -> bool {
        let Some(details) = &self.details else {
            return true;
        };
        let mut used = std::collections::HashSet::new();
        let mut action = |id: &String| {
            self.items.contains(id)
                && actions.iter().any(|a| a.id == *id)
                && used.insert(id.clone())
        };
        details.menu.len() <= 10
            && details.rows.len() <= 12
            && details.menu.iter().all(&mut action)
            && details.primary.as_ref().is_none_or(&mut action)
            && details.rows.iter().all(|r| {
                label(&r.label, 120)
                    && label(&r.value, 256)
                    && (!r.copy || r.action.is_none())
                    && r.action.as_ref().is_none_or(&mut action)
            })
    }
}

impl Dashboard {
    // Layout may only arrange the controls that the host already validated.
    // Never allow a hidden action, a duplicate target, or a poll presented as a button.
    fn valid(
        &self,
        mut ids: std::collections::HashSet<String>,
        qr: bool,
        actions: &[PanelAction],
    ) -> bool {
        (1..=12).contains(&self.sections.len())
            && self.sections.iter().filter(|s| s.qr).count() == usize::from(qr)
            && self.sections.iter().all(|s| {
                label(&s.title, 100)
                    && (s.body.is_empty() || label(&s.body.replace('\n', " "), 900))
                    && (!s.items.is_empty()
                        || !s.body.is_empty()
                        || s.qr
                        || s.details.as_ref().is_some_and(|d| !d.rows.is_empty()))
                    && s.valid_details(actions)
                    && s.items.iter().all(|id| ids.remove(id))
            })
            && ids.is_empty()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "type", rename_all = "camelCase")]
pub(super) enum Control {
    Path {
        id: String,
        label: String,
        directory: bool,
        extension: String,
    },
    Section {
        label: String,
    },
    Toggle {
        id: String,
        label: String,
        on: bool,
    },
    Choice {
        id: String,
        label: String,
        selected: String,
        options: Vec<Choice>,
    },
    Input {
        id: String,
        label: String,
        placeholder: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Choice {
    pub detail: Option<String>,
    pub value: String,
    pub label: String,
}

fn key(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

impl PanelSpec {
    fn valid(&self) -> bool {
        let layout = self.live.as_ref().and_then(|live| live.dashboard.as_ref());
        let (max_items, max_label) = if layout.is_some() {
            (56, 180)
        } else {
            (16, 120)
        };
        let mut ids = std::collections::HashSet::new();
        let mut allow = |id: &str| key(id) && ids.insert(id.to_owned());
        if !label(&self.title, 100)
            || !(self.body.is_empty() || label(&self.body.replace('\n', " "), 600))
            || self.qr.as_ref().is_some_and(|qr| !label(qr, 512))
            || self.actions.len() > max_items
            || !self
                .actions
                .iter()
                .all(|a| allow(&a.id) && label(&a.label, max_label))
        {
            return false;
        }
        let Some(live) = &self.live else { return true };
        live.bound_projects.len() <= 8192
            && (!live.busy || (layout.is_some() && live.poll.is_some()))
            && (layout.is_some() || live.controls.len() <= 8)
            && self.actions.len() + live.controls.len() <= max_items
            && live.poll.as_deref().is_none_or(&mut allow)
            && live.expires_at.is_none_or(|t| t <= 9_999_999_999_999)
            && live.controls.iter().all(|c| match c {
                Control::Section { label: s } => layout.is_none() && label(s, 120),
                Control::Path {
                    id,
                    label: s,
                    directory,
                    extension,
                } => {
                    allow(id)
                        && label(s, 120)
                        && extension.len() <= 16
                        && (!directory || extension.is_empty())
                        && extension.bytes().all(|c| c.is_ascii_alphanumeric())
                }
                Control::Toggle { id, label: s, .. } => allow(id) && label(s, 120),
                Control::Input {
                    id,
                    label: s,
                    placeholder,
                } => {
                    allow(id)
                        && label(s, 120)
                        && (placeholder.is_empty() || label(placeholder, 120))
                }
                Control::Choice {
                    id,
                    label: s,
                    selected,
                    options,
                } => {
                    let mut values = std::collections::HashSet::new();
                    allow(id)
                        && label(s, 120)
                        && (1..=24).contains(&options.len())
                        && options.iter().all(|o| {
                            key(&o.value)
                                && values.insert(&o.value)
                                && label(&o.label, 120)
                                && o.detail
                                    .as_ref()
                                    .is_none_or(|d| layout.is_some() && label(d, 120))
                        })
                        && values.contains(selected)
                }
            })
            && layout.is_none_or(|layout| {
                if let Some(poll) = &live.poll {
                    ids.remove(poll);
                }
                layout.valid(ids, self.qr.is_some(), &self.actions)
            })
    }
}

#[test]
fn path_controls_reject_filters_on_directories_and_invalid_extensions() {
    let valid = |directory: bool, extension: &str| {
        let panel: PanelSpec = serde_json::from_value(serde_json::json!({
            "title": "Project", "body": "", "actions": [],
            "live": { "controls": [{
                "type":"path", "id":"pick", "label":"Path",
                "directory":directory, "extension":extension
            }]}
        }))
        .unwrap();
        panel.valid()
    };
    assert!(valid(true, ""));
    assert!(valid(false, "zip"));
    assert!(!valid(true, "zip"));
    assert!(!valid(false, "zip;*.exe"));
    assert!(!valid(false, "/path"));
}

pub(super) enum Effect {
    Message(String),
    // Only Host::execute can construct this; never accepted from a JSON reply.
    Terminal(super::terminal_stream::Stream),
    Menu,
    Settings,
    Storage(PathBuf),
    Copy(String),
    Panel(PanelSpec),
}

pub(super) fn decode(
    reply: Value,
    allowed: bool,
    storage: impl FnOnce() -> Result<PathBuf>,
) -> Result<Effect> {
    if let Value::String(text) = reply {
        ensure!(
            label(&text, 360),
            "无效的插件响应 / Invalid command response"
        );
        return Ok(Effect::Message(text));
    }
    ensure!(allowed, "插件未声明宿主服务 / Undeclared host service");
    let request: Request = serde_json::from_value(reply)
        .map_err(|_| anyhow::anyhow!("插件服务请求无效 / Invalid service request"))?;
    Ok(match request {
        Request::Menu {} => Effect::Menu,
        Request::Settings {} => Effect::Settings,
        Request::Storage {} => Effect::Storage(storage()?),
        Request::Panel(panel) => {
            ensure!(panel.valid(), "插件面板无效 / Invalid plugin panel");
            Effect::Panel(*panel)
        }
        Request::Copy { text } => {
            ensure!(label(&text, 120), "无效的复制内容 / Invalid copy request");
            Effect::Copy(text)
        }
    })
}

#[test]
fn dashboard_layout_can_only_reorder_visible_rows() {
    use serde_json::json;
    let panel = json!({"service":"panel","title":"Demo","body":"Connected",
      "qr":"demo", "actions":[{"id":"run","label":"Start"}],
      "live":{"poll":"tick","controls":[{"type":"toggle","id":"feature","label":"Enable","on":false}],
      "dashboard":{"sections":[{"side":"left","title":"Local","items":["run"]},{"side":"right","title":"Pair","items":["feature"],"qr":true}]}}});
    let parse = |p| decode(p, true, || unreachable!());
    assert!(parse(panel.clone()).is_ok());
    let mut rich = panel.clone();
    let details = json!({"rows":[{"label":"Device","value":"Now","action":"run","copy":false}],
        "menu":[], "primary":null,"project":false});
    rich["live"]["dashboard"]["sections"][0]["details"] = details;
    assert!(parse(rich.clone()).is_ok());
    for (pointer, bad) in [
        ("/menu", json!(["run"])),
        ("/primary", json!("run")),
        ("/rows/0/action", json!("tick")),
        ("/rows/0/action", json!("feature")),
        ("/rows/0/copy", json!(true)),
        ("/rows/0/label", json!("bad\nlabel")),
    ] {
        let mut invalid = rich.clone();
        *invalid["live"]["dashboard"]["sections"][0]["details"]
            .pointer_mut(pointer)
            .unwrap() = bad;
        assert!(parse(invalid).is_err(), "{pointer}");
    }
    let mut hints = panel.clone();
    hints["live"]["boundProjects"] = json!([1, 2]);
    assert!(parse(hints.clone()).is_ok());
    hints["live"]["profileNames"] = json!({"codex":["A"],"claude":[]});
    assert!(parse(hints).is_err());
    assert!(
        decode(
            json!({"service":"importProfile","request":{}}),
            true,
            || unreachable!()
        )
        .is_err()
    );
    let mut busy = panel.clone();
    busy["live"]["busy"] = json!(true);
    assert!(parse(busy.clone()).is_ok());
    for field in ["poll", "dashboard"] {
        let mut invalid = busy.clone();
        invalid["live"].as_object_mut().unwrap().remove(field);
        assert!(parse(invalid).is_err(), "busy without {field}");
    }
    for (path, value) in [
        ("/live/dashboard/sections/0/items", json!([])),
        ("/live/dashboard/sections/0/items", json!(["run", "tick"])),
        (
            "/live/dashboard/sections/0/items",
            json!(["run", "feature"]),
        ),
        ("/live/dashboard/sections/0/items", json!(["run", "other"])),
        ("/live/dashboard/sections/1/qr", json!(false)),
        ("/live/dashboard/sections/1/side", json!("hidden")),
        ("/live/dashboard/sections/1/title", json!("\u{202e}bad")),
    ] {
        let mut p = panel.clone();
        *p.pointer_mut(path).unwrap() = value;
        assert!(parse(p).is_err(), "{path}");
    }
}

#[test]
fn panels_limit_display_data_and_allow_only_opaque_actions() {
    use serde_json::json;
    let panel = json!({"service":"panel","title":"配对","body":"Line 1\nLine 2",
        "qr":"a".repeat(512),"actions":[{"id":"a.b-0_1","label":"Paste","paste":true}]});
    let parse = |v| decode(v, true, || unreachable!());
    assert!(matches!(parse(panel.clone()),Ok(Effect::Panel(spec)) if spec.actions[0].paste));
    assert!(decode(panel.clone(), false, || unreachable!()).is_err());
    for (field, value) in [
        ("title", json!("x".repeat(101))),
        ("body", json!("x".repeat(601))),
        ("body", json!("\u{202e}bad")),
        ("qr", json!("x".repeat(513))),
        (
            "actions",
            json!([{"id":"x","label":"y","command":"terminal"}]),
        ),
        ("actions", json!([{"id":"x/y","label":"y"}])),
        (
            "actions",
            json!([{"id":"x","label":"y"},{"id":"x","label":"z"}]),
        ),
        (
            "actions",
            json!(
                (0..17)
                    .map(|i| json!({"id":i.to_string(),"label":"z"}))
                    .collect::<Vec<_>>()
            ),
        ),
    ] {
        let mut bad = panel.clone();
        bad[field] = value;
        assert!(parse(bad).is_err());
    }
}

#[test]
fn requests_cannot_target_paths_peers_or_run_without_the_capability() {
    use serde_json::json;
    for bad in [
        json!({"service":"storage","path":".."}),
        json!({"service":"settings","plugin":"other.id"}),
        json!({"service":"exec"}),
        json!({"service":"terminal"}),
        json!({"service":"copy","text":"a\nb"}),
        json!({"service":"copy","text":"x".repeat(121)}),
        json!({"service":"menu","extra":null}),
    ] {
        assert!(decode(bad, true, || unreachable!()).is_err());
    }
    assert!(decode(json!({"service":"storage"}), false, || unreachable!()).is_err());
    assert!(matches!(
        decode(json!("ready"), false, || unreachable!()),
        Ok(Effect::Message(_))
    ));
}

#[test]
fn live_controls_share_the_action_namespace_and_bound_the_choices() {
    use serde_json::json;
    let panel = json!({"service":"panel","title":"Test","body":"","actions":[{"id":"ok","label":"Go"}],
    "live":{"poll":"tick","expiresAt":1000,"controls":[
        {"type":"choice","id":"pick","label":"Pick","selected":"x","options":[{"value":"x","label":"X"}]},
        {"type":"section","label":"Group"},{"type":"input","id":"url","label":"Link","placeholder":""},
        {"type":"toggle","id":"enabled","label":"Enabled","on":false}
    ]}});
    let parse = |p| decode(p, true, || unreachable!());
    assert!(parse(panel.clone()).is_ok());
    for (path, value) in [
        ("/live/poll", json!("ok")),
        ("/live/controls/2/id", json!("tick")),
        ("/live/controls/0/selected", json!("wrong")),
        (
            "/live/controls/0/options",
            json!(vec![json!({"value":"x","label":"X"}); 2]),
        ),
        (
            "/live/controls",
            json!(vec![json!({"type":"section","label":"Group"}); 9]),
        ),
    ] {
        let mut bad = panel.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(parse(bad).is_err(), "{path}");
    }
}
