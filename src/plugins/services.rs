//! Single response to a user command, never an unsolicited sidecar message.
//! No paths, URLs, project selectors, executable names or plugin IDs on this wire.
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
}

pub(super) enum Effect {
    Message(String),
    // Only Host::execute can construct this; never accepted from a JSON reply.
    Terminal(super::terminal_stream::Stream),
    Menu,
    Settings,
    Storage(PathBuf),
    Copy(String),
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
        Request::Copy { text } => {
            ensure!(label(&text, 120), "无效的复制内容 / Invalid copy request");
            Effect::Copy(text)
        }
    })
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
