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
    Panel(PanelSpec),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PanelSpec {
    pub title: String,
    pub body: String,
    pub qr: Option<String>,
    pub actions: Vec<PanelAction>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PanelAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub paste: bool,
}

impl PanelSpec {
    fn valid(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        label(&self.title, 100)
            && (self.body.is_empty() || label(&self.body.replace('\n', " "), 600))
            && self.qr.as_ref().is_none_or(|qr| label(qr, 512))
            && self.actions.len() <= 16
            && self.actions.iter().all(|a| {
                (1..=64).contains(&a.id.len())
                    && a.id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                    && ids.insert(&a.id)
                    && label(&a.label, 120)
            })
    }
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
            Effect::Panel(panel)
        }
        Request::Copy { text } => {
            ensure!(label(&text, 120), "无效的复制内容 / Invalid copy request");
            Effect::Copy(text)
        }
    })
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
