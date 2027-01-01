//! Native CLI-Manager v1 sidecar. stdout is reserved for the host protocol.
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

pub mod bridge;
pub mod component;
pub mod terminal;

/// Aggregate agent state only. No terminal text, project identifiers or credentials.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Activity {
    #[default]
    Idle,
    Working,
    Waiting,
    Success,
    Error,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActivityParams {
    state: Activity,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostContext {
    pub api_version: u32,
    pub host_version: String,
    pub platform: String,
    pub available: Vec<String>,
    pub unavailable: Vec<String>,
    pub granted: Vec<String>,
    pub presentation: Option<Presentation>,
}

/// Logical pixels and #rrggbb colors from the active host, only for ui.presentation.v1.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Presentation {
    pub locale: String,
    pub light: bool,
    pub icon_style: String,
    pub font_family: String,
    pub font_size: u8,
    pub button_height: f32,
    pub button_radius: f32,
    pub button_gap: f32,
    pub colors: std::collections::BTreeMap<String, String>,
}

impl HostContext {
    pub fn supports(&self, name: &str) -> bool {
        self.available.iter().any(|s| s == name)
    }
    pub fn granted(&self, permission: &str) -> bool {
        self.granted.iter().any(|s| s == permission)
    }
}

/// Declare host.context.v1 to receive a snapshot after initialize and on changes.
pub fn serve_with_host(
    id: &str,
    version: &str,
    handler: impl FnMut(&str, &Settings) -> String,
    mut context: impl FnMut(HostContext),
    mut activity: impl FnMut(Activity),
) -> io::Result<()> {
    session(
        io::stdin().lock(),
        io::stdout().lock(),
        id,
        version,
        handler,
        Some(&mut activity),
        Some(&mut context),
    )
}

/// Additional scalar types for settings.form.v1. Legacy callbacks still receive bools only.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum Field {
    Switch(bool),
    Number(i32),
    Choice(String),
}
pub type Fields = std::collections::BTreeMap<String, Field>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentEvent {
    SessionStart,
    Running,
    Waiting,
    Question,
    Reminder,
    Finished,
    Failure,
    Interrupted,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEvents {
    pub state: Activity,
    pub events: Vec<AgentEvent>,
    pub dropped: u64,
}

#[derive(Default, Clone, serde::Serialize)]
pub struct Dashboard {
    pub sections: Vec<DashboardSection>,
    /// Two-column only: the nth left and nth right card share one height.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub aligned: bool,
}

#[derive(Clone, serde::Serialize)]
pub struct DashboardSection {
    pub side: Side,
    pub title: String,
    pub body: String,
    pub items: Vec<String>,
    pub qr: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<DashboardDetails>,
}

/// ui.panel.rows.v1. All routed actions must also be listed in section.items.
#[derive(Default, Clone, serde::Serialize)]
pub struct DashboardDetails {
    pub rows: Vec<DashboardRow>,
    pub menu: Vec<String>,
    pub primary: Option<String>,
    /// Display the host's project name without sharing it with the plugin.
    pub project: bool,
}

#[derive(Default, Clone, serde::Serialize)]
pub struct DashboardRow {
    pub label: String,
    pub value: String,
    pub action: Option<String>,
    pub copy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inline: Vec<String>,
    /// Draws the row as a record: status dot and name first, value on its own
    /// line. The dot is only a hint, so value must also say the state in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<RowStatus>,
}

#[derive(serde::Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RowStatus {
    Online,
    Busy,
    Error,
    Offline,
}

#[derive(serde::Serialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
}

/// Optional data for ui.panel.live.v1. Poll is a read-only action that the
/// host invokes only while this panel is visible. Expiry uses Unix milliseconds.
#[derive(Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    /// workspace.selection.v1: display hints for native pickers, not grants.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bound_projects: Vec<u64>,
    /// ui.panel.inline.v1: keep the dashboard visible, granting only the status poll.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub busy: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dashboard: Option<Dashboard>,
    pub controls: Vec<Control>,
    pub poll: Option<String>,
    pub expires_at: Option<u64>,
}

#[derive(Clone, serde::Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Control {
    /// ui.panel.path.v1: one user-selected path, delivered as panelAction.text.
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
        #[serde(default, skip_serializing_if = "String::is_empty")]
        value: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        note: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        icon: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        beside: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        masked: bool,
    },
}

#[derive(Clone, serde::Serialize)]
pub struct Choice {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub value: String,
    pub label: String,
}

#[derive(Clone, serde::Serialize)]
pub struct Panel {
    pub title: String,
    pub body: String,
    pub qr: Option<String>,
    pub actions: Vec<PanelAction>,
}

#[derive(Clone, serde::Serialize)]
pub struct PanelAction {
    pub id: String,
    pub label: String,
    pub confirm: bool,
    pub paste: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub danger: bool,
}

/// A single reply to a user-invoked command. Services never accept paths or foreign plugin IDs.
pub enum Reply {
    Panel(Panel),
    LivePanel(Panel, Live),
    Message(String),
    Menu,
    Settings,
    Storage,
    Copy(String),
    /// Legacy runtime.component.v1 only. Current hosts do not launch components this way.
    Manage,
    /// Run this verified package’s independent entry after explicit v2 consent.
    Component(Value),
    /// component.package.v1: GitHub releases index, or one named release asset.
    GithubRelease {
        repository: String,
        asset: Option<(String, String)>,
    },
    /// Legacy runtime.component.v1 only. In v2, recovery belongs to the worker.
    Recover,
}
impl From<String> for Reply {
    fn from(text: String) -> Self {
        Self::Message(text)
    }
}
impl From<&str> for Reply {
    fn from(text: &str) -> Self {
        Self::Message(text.to_owned())
    }
}
impl Reply {
    fn wire(self) -> io::Result<Value> {
        Ok(match self {
            Self::LivePanel(panel, live) => {
                let mut result = Self::Panel(panel).wire()?;
                result["live"] = serde_json::to_value(live)?;
                result
            }
            Self::Panel(panel) => {
                let mut result = serde_json::to_value(panel)?;
                result["service"] = json!("panel");
                result
            }
            Self::Message(text) if valid_result(&text) => Value::String(text),
            Self::GithubRelease { repository, asset } => {
                json!({"service":"githubRelease","repository":repository,"asset":asset})
            }
            Self::Component(request) if request.is_object() => {
                json!({"service":"componentV2","request":request})
            }
            Self::Manage => json!({"service":"managed"}),
            Self::Recover => json!({"service":"recover"}),
            Self::Menu => json!({"service":"menu"}),
            Self::Settings => json!({"service":"settings"}),
            Self::Storage => json!({"service":"storage"}),
            Self::Copy(text) if text.len() <= 120 && valid_result(&text) => {
                json!({"service":"copy","text":text})
            }
            _ => return Err(invalid()),
        })
    }
}

#[derive(Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProjectRef {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub group: Vec<String>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComponentResult {
    error: Option<String>,
}

pub trait Plugin {
    /// The host owns the temporary file. Consume it before returning.
    fn release_file(&mut self, _: Result<std::path::PathBuf, String>) -> io::Result<Reply> {
        Err(invalid())
    }
    fn component_status(&mut self, _: String) -> io::Result<Reply> {
        Err(invalid())
    }
    fn exchange(&mut self, _: Vec<ProjectRef>) -> io::Result<()> {
        Err(invalid())
    }
    fn component_result(&mut self, _: Option<String>) -> io::Result<Reply> {
        Err(invalid())
    }

    /// Only sent for a currently displayed ui.panel.v1 action.
    fn panel_action(&mut self, _: &str, _: Option<String>, _: Option<u64>) -> io::Result<Reply> {
        Err(invalid())
    }
    fn bound_command(&mut self, command: &str, settings: &Fields, _: u64) -> io::Result<Reply> {
        self.command(command, settings)
    }
    fn events(&mut self, _: AgentEvents) -> io::Result<()> {
        Err(invalid())
    }
    fn command(&mut self, command: &str, settings: &Fields) -> io::Result<Reply>;
    fn context(&mut self, _: HostContext) -> io::Result<()> {
        Err(invalid())
    }
    fn activity(&mut self, _: Activity) -> io::Result<()> {
        Err(invalid())
    }
}

pub fn serve_plugin(id: &str, version: &str, plugin: impl Plugin) -> io::Result<()> {
    run_plugin(io::stdin().lock(), io::stdout().lock(), id, version, plugin)
}

pub type Settings = std::collections::BTreeMap<String, bool>;
const MAX_FRAME: u64 = 65536;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u64,
    jsonrpc: String,
    method: String,
    params: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    command: String,
    settings: Fields,
    binding: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelInput {
    exchange: Option<Vec<ProjectRef>>,
    component: Option<bool>,
    action: String,
    text: Option<String>,
    binding: Option<u64>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid CLI-Manager v1 message")
}

fn valid_result(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 360
        && !s.chars().any(|c| c.is_control() ||
            matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

/// Handle a single host connection until shutdown or EOF. The command callback runs
/// synchronously and should return a short, single-line message within five seconds.
pub fn serve(
    id: &str,
    version: &str,
    handler: impl FnMut(&str, &Settings) -> String,
) -> io::Result<()> {
    session(
        io::stdin().lock(),
        io::stdout().lock(),
        id,
        version,
        handler,
        None,
        None,
    )
}

/// Optional v1 extension. Declare a boolean setting named host.agentActivity
/// with default=false. Older hosts simply never send this request.
pub fn serve_with_activity(
    id: &str,
    version: &str,
    handler: impl FnMut(&str, &Settings) -> String,
    mut activity: impl FnMut(Activity),
) -> io::Result<()> {
    session(
        io::stdin().lock(),
        io::stdout().lock(),
        id,
        version,
        handler,
        Some(&mut activity),
        None,
    )
}

fn session(
    input: impl BufRead,
    output: impl Write,
    id: &str,
    version: &str,
    handler: impl FnMut(&str, &Settings) -> String,
    activity: Option<&mut dyn FnMut(Activity)>,
    context: Option<&mut dyn FnMut(HostContext)>,
) -> io::Result<()> {
    struct Legacy<'a, 'b, H> {
        handler: H,
        activity: Option<&'a mut dyn FnMut(Activity)>,
        context: Option<&'b mut dyn FnMut(HostContext)>,
    }
    impl<H: FnMut(&str, &Settings) -> String> Plugin for Legacy<'_, '_, H> {
        fn command(&mut self, command: &str, settings: &Fields) -> io::Result<Reply> {
            let flags = settings
                .iter()
                .map(|(key, value)| match value {
                    Field::Switch(on) => Ok((key.clone(), *on)),
                    _ => Err(invalid()),
                })
                .collect::<io::Result<Settings>>()?;
            Ok((self.handler)(command, &flags).into())
        }
        fn context(&mut self, value: HostContext) -> io::Result<()> {
            self.context.as_mut().ok_or_else(invalid)?(value);
            Ok(())
        }
        fn activity(&mut self, value: Activity) -> io::Result<()> {
            self.activity.as_mut().ok_or_else(invalid)?(value);
            Ok(())
        }
    }
    run_plugin(
        input,
        output,
        id,
        version,
        Legacy {
            handler,
            activity,
            context,
        },
    )
}

fn run_plugin(
    mut input: impl BufRead,
    mut output: impl Write,
    id: &str,
    version: &str,
    mut plugin: impl Plugin,
) -> io::Result<()> {
    let identity = json!({"apiVersion":1,"id":id,"version":version});
    let mut initialized = false;
    let mut pending: Option<(&str, bool)> = None;
    let mut frame = Vec::new();
    loop {
        frame.clear();
        if input
            .by_ref()
            .take(MAX_FRAME + 1)
            .read_until(b'\n', &mut frame)?
            == 0
        {
            return Ok(());
        }
        if frame.len() as u64 > MAX_FRAME || frame.last() != Some(&b'\n') {
            return Err(invalid());
        }
        let request: Request = serde_json::from_slice(&frame)?;
        if request.jsonrpc != "2.0" {
            return Err(invalid());
        }
        let method = request.method.as_str();
        let stale = initialized
            && matches!(method, "releaseFile" | "componentResult")
            && pending.map(|(expected, _)| expected) != Some(method);
        let upgrade = pending == Some(("releaseFile", true));
        let result = if stale {
            json!("Stale operation")
        } else {
            if matches!(
                method,
                "releaseFile" | "componentResult" | "executeCommand" | "panelAction"
            ) {
                pending = None;
            }
            match method {
                "initialize" if !initialized && request.params == identity => {
                    initialized = true;
                    identity.clone()
                }
                "ping" if initialized && request.params == json!({}) => json!("pong"),
                "hostContext" if initialized => {
                    let payload: HostContext = serde_json::from_value(request.params)?;
                    if payload.api_version != 1 {
                        return Err(invalid());
                    }
                    plugin.context(payload)?;
                    Value::Null
                }
                "agentEvents" if initialized => {
                    let batch: AgentEvents = serde_json::from_value(request.params)?;
                    if batch.events.is_empty() || batch.events.len() > 32 {
                        return Err(invalid());
                    }
                    plugin.events(batch)?;
                    Value::Null
                }
                "agentActivity" if initialized => {
                    let params: ActivityParams = serde_json::from_value(request.params)?;
                    plugin.activity(params.state)?;
                    Value::Null
                }
                "executeCommand" if initialized => {
                    let cmd: Command = serde_json::from_value(request.params)?;
                    match cmd.binding {
                        Some(key) => plugin.bound_command(&cmd.command, &cmd.settings, key)?,
                        None => plugin.command(&cmd.command, &cmd.settings)?,
                    }
                    .wire()?
                }
                "panelAction" if initialized => {
                    let input: PanelInput = serde_json::from_value(request.params)?;
                    if !(1..=64).contains(&input.action.len())
                        || !input
                            .action
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                        || input
                            .text
                            .as_ref()
                            .is_some_and(|v| v.len() > 4096 || v.chars().any(char::is_control))
                    {
                        return Err(invalid());
                    }
                    component::grant(&input.action, input.component)?;
                    if let Some(projects) = input.exchange {
                        plugin.exchange(projects)?;
                    }
                    let reply = plugin
                        .panel_action(&input.action, input.text, input.binding)?
                        .wire()?;
                    pending = component::callback(&input.action, &reply)?
                        .map(|method| (method, input.action == "component.upgrade"));
                    reply
                }
                "releaseFile" if initialized => {
                    let file = match (
                        request.params["path"].as_str(),
                        request.params["error"].as_str(),
                    ) {
                        (Some(path), None) if std::path::Path::new(path).is_absolute() => {
                            Ok(path.into())
                        }
                        (None, Some(error)) => Err(error.to_owned()),
                        _ => return Err(invalid()),
                    };
                    let downloaded = file.is_ok();
                    let reply = plugin.release_file(file)?.wire()?;
                    if reply["service"] == "componentV2" {
                        if !upgrade || !downloaded {
                            return Err(invalid());
                        }
                        pending = Some(("componentResult", false));
                    }
                    reply
                }
                "componentStatus" if initialized => plugin
                    .component_status(
                        request.params["status"]
                            .as_str()
                            .ok_or_else(invalid)?
                            .to_owned(),
                    )?
                    .wire()?,
                "componentResult" if initialized => plugin
                    .component_result(
                        serde_json::from_value::<ComponentResult>(request.params)?.error,
                    )?
                    .wire()?,
                "shutdown" if initialized && request.params == json!({}) => Value::Null,
                _ => return Err(invalid()),
            }
        };
        let reply = json!({"jsonrpc":"2.0","id":request.id,"result":result});
        let mut bytes = serde_json::to_vec(&reply)?;
        bytes.push(b'\n');
        if bytes.len() as u64 > MAX_FRAME {
            return Err(invalid());
        }
        output.write_all(&bytes)?;
        output.flush()?;
        if request.method == "shutdown" {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(methods: &[(&str, Value)]) -> io::Result<Vec<Value>> {
        let mut input = Vec::new();
        let mut out = Vec::new();
        for (id, (method, params)) in methods.iter().enumerate() {
            let request = json!({"method":method,"params":params,"id":id+1,"jsonrpc":"2.0"});
            serde_json::to_writer(&mut input, &request)?;
            input.push(b'\n');
        }
        session(
            input.as_slice(),
            &mut out,
            "demo.test",
            "0.1.0",
            |cmd, settings| {
                if settings.get("compact") == Some(&true) {
                    format!("Hi {cmd}")
                } else {
                    cmd.into()
                }
            },
            None,
            None,
        )?;
        out.lines()
            .map(|s| Ok(serde_json::from_str(&s?)?))
            .collect()
    }

    fn init() -> (&'static str, Value) {
        (
            "initialize",
            json!({"apiVersion":1,"id":"demo.test","version":"0.1.0"}),
        )
    }

    #[test]
    fn confirmed_component_and_project_exchange_use_separate_frames() -> io::Result<()> {
        struct Bridge;
        impl Plugin for Bridge {
            fn command(&mut self, _: &str, _: &Fields) -> io::Result<Reply> {
                Err(invalid())
            }
            fn exchange(&mut self, rows: Vec<ProjectRef>) -> io::Result<()> {
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].id, 2);
                assert!(rows[0].path.is_empty());
                Ok(())
            }
            fn panel_action(
                &mut self,
                action: &str,
                _: Option<String>,
                _: Option<u64>,
            ) -> io::Result<Reply> {
                match action {
                    "component.restart" => Ok(Reply::Component(json!({"port":42}))),
                    "workspace.resume" => Ok("selected".into()),
                    _ => Err(invalid()),
                }
            }
            fn component_result(&mut self, error: Option<String>) -> io::Result<Reply> {
                assert!(error.is_none());
                Ok("ready".into())
            }
        }
        let mut out = vec![];
        let mut input = String::new();
        for (id, (method, params)) in [
            init(),
            (
                "panelAction",
                json!({"action":"component.restart","component":true}),
            ),
            ("componentResult", json!({"error":null})),
            (
                "panelAction",
                json!({"action":"workspace.resume","binding":2,"exchange":[{"id":2}]}),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            input.push_str(&format!(
                "{}\n",
                json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
            ));
        }
        run_plugin(input.as_bytes(), &mut out, "demo.test", "0.1.0", Bridge)?;
        let replies = String::from_utf8(out).unwrap();
        assert!(
            replies.contains("\"service\":\"componentV2\"")
                && replies.contains("ready")
                && replies.contains("selected")
        );
        Ok(())
    }

    #[test]
    fn upgrade_only_chains_one_successful_transfer_to_one_restart() -> io::Result<()> {
        struct Upgrade;
        impl Plugin for Upgrade {
            fn command(&mut self, _: &str, _: &Fields) -> io::Result<Reply> {
                Err(invalid())
            }
            fn panel_action(
                &mut self,
                _: &str,
                _: Option<String>,
                _: Option<u64>,
            ) -> io::Result<Reply> {
                Ok(Reply::GithubRelease {
                    repository: "owner/demo".into(),
                    asset: Some(("v1".into(), "demo.zip".into())),
                })
            }
            fn release_file(&mut self, _: Result<std::path::PathBuf, String>) -> io::Result<Reply> {
                Ok(Reply::Component(json!({"id":42})))
            }
            fn component_result(&mut self, _: Option<String>) -> io::Result<Reply> {
                Ok("applied".into())
            }
        }
        let run = |action: &str, file: Value| -> io::Result<String> {
            let mut input = String::new();
            for (id, (method, params)) in [
                init(),
                ("panelAction", json!({"action":action,"component":true})),
                ("releaseFile", file.clone()),
                ("releaseFile", file),
                ("componentResult", json!({"error":null})),
                ("componentResult", json!({"error":null})),
            ]
            .into_iter()
            .enumerate()
            {
                input.push_str(&format!(
                    "{}\n",
                    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
                ));
            }
            let mut out = Vec::new();
            run_plugin(input.as_bytes(), &mut out, "demo.test", "0.1.0", Upgrade)?;
            Ok(String::from_utf8(out).unwrap())
        };
        let file = json!({"path":std::env::current_dir()?.join("demo.zip")});
        assert!(run("component.install", file.clone()).is_err());
        assert!(run("component.upgrade", json!({"error":"offline"})).is_err());
        let out = run("component.upgrade", file)?;
        assert_eq!(out.matches("applied").count(), 1);
        assert_eq!(out.matches("Stale operation").count(), 2);
        Ok(())
    }

    #[test]
    fn package_callbacks_require_confirmation_and_one_result() -> io::Result<()> {
        struct Packages;
        impl Plugin for Packages {
            fn command(&mut self, _: &str, _: &Fields) -> io::Result<Reply> {
                Err(invalid())
            }
            fn panel_action(
                &mut self,
                _: &str,
                _: Option<String>,
                _: Option<u64>,
            ) -> io::Result<Reply> {
                Ok(Reply::GithubRelease {
                    repository: "owner/demo".into(),
                    asset: Some(("v1".into(), "demo.zip".into())),
                })
            }
            fn release_file(
                &mut self,
                file: Result<std::path::PathBuf, String>,
            ) -> io::Result<Reply> {
                assert_eq!(file.unwrap_err(), "offline");
                Ok("retry".into())
            }
        }
        let run = |grant: Value, payload: Value| -> io::Result<String> {
            let mut input = String::new();
            let mut out = Vec::new();
            for (id, (method, params)) in [init(), ("panelAction", grant), ("releaseFile", payload)]
                .into_iter()
                .enumerate()
            {
                input.push_str(&format!(
                    "{}\n",
                    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
                ));
            }
            run_plugin(input.as_bytes(), &mut out, "demo.test", "0.1.0", Packages)?;
            Ok(String::from_utf8(out).unwrap())
        };
        for id in [
            "component.start",
            "component.stop",
            "component.restart",
            "component.listen",
        ] {
            for params in [json!({"action":id}), json!({"action":id,"component":false})] {
                assert!(run(params, json!({"error":"offline"})).is_err());
            }
        }
        let grant = json!({"action":"component.install","component":true});
        let error = json!({"error":"offline"});
        let output = run(grant.clone(), error.clone())?;
        assert!(
            output.contains("githubRelease")
                && output.contains("demo.zip")
                && output.contains("retry")
        );
        assert!(run(json!({"action":"component.install"}), error).is_err());
        assert!(run(grant.clone(), json!({"path":"relative"})).is_err());
        assert!(run(grant, json!({"error":"offline","path":"anything"})).is_err());
        Ok(())
    }

    #[test]
    fn panel_callback_is_bound_and_rejects_extra_input() -> io::Result<()> {
        struct Example;
        impl Plugin for Example {
            fn command(&mut self, _: &str, _: &Fields) -> io::Result<Reply> {
                Err(invalid())
            }
            fn panel_action(
                &mut self,
                action: &str,
                text: Option<String>,
                binding: Option<u64>,
            ) -> io::Result<Reply> {
                assert_eq!(
                    (action, text.as_deref(), binding),
                    ("connect", Some("one"), Some(42))
                );
                Ok(Reply::Panel(Panel {
                    title: "Test".into(),
                    body: "OK".into(),
                    qr: None,
                    actions: vec![],
                }))
            }
        }
        let request = |params: Value| -> io::Result<String> {
            let mut out = Vec::new();
            let input = format!(
                "{}\n{}\n",
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":init().1}),
                json!({"jsonrpc":"2.0","id":2,"method":"panelAction","params":params})
            );
            run_plugin(input.as_bytes(), &mut out, "demo.test", "0.1.0", Example)?;
            Ok(String::from_utf8(out).unwrap())
        };
        let reply = request(json!({"action":"connect","binding":42,"text":"one"}))?;
        assert!(reply.contains("\"service\":\"panel\"") && !reply.contains("one"));
        for bad in [
            json!({"action":"a/b"}),
            json!({"action":"a","text":"x\n"}),
            json!({"action":"a","text":"x".repeat(4097)}),
            json!({"action":"a","file":"path"}),
        ] {
            assert!(request(bad).is_err());
        }
        Ok(())
    }

    #[test]
    fn bounded_host_services() {
        assert!(Reply::Copy("x".repeat(121)).wire().is_err());
        assert!(Reply::Copy("a\nb".into()).wire().is_err());
        assert_eq!(Reply::Menu.wire().unwrap(), json!({"service":"menu"}));
        assert_eq!(
            Reply::Copy("OK".into()).wire().unwrap(),
            json!({"service":"copy","text":"OK"})
        );
    }

    #[test]
    fn handshakes_routes_commands_and_stops() {
        let values = run(&[
            init(),
            ("ping", json!({})),
            (
                "executeCommand",
                json!({"command":"Hello","settings":{"compact":true}}),
            ),
            ("shutdown", json!({})),
            ("ping", json!({})),
        ])
        .unwrap();
        assert_eq!(values.len(), 4);
        assert_eq!(values[0]["result"], init().1);
        assert_eq!(values[1]["result"], "pong");
        assert_eq!(
            values[2],
            json!({"jsonrpc":"2.0","id":3,"result":"Hi Hello"})
        );
        assert!(values[3]["result"].is_null());
        assert!(run(&[]).unwrap().is_empty());
    }

    #[test]
    fn rejects_bad_state_or_unusable_results() {
        for bad in [
            vec![("ping", json!({}))],
            vec![("initialize", json!({"apiVersion":2}))],
            vec![init(), init()],
            vec![
                init(),
                (
                    "executeCommand",
                    json!({"command":"x","settings":{"bad":1}}),
                ),
            ],
            vec![
                init(),
                ("executeCommand", json!({"command":"a\nb","settings":{}})),
            ],
            vec![
                init(),
                (
                    "executeCommand",
                    json!({"command":"x".repeat(361),"settings":{}}),
                ),
            ],
            vec![
                init(),
                (
                    "executeCommand",
                    json!({"command":"x".repeat(70000),"settings":{}}),
                ),
            ],
        ] {
            assert!(run(&bad).is_err());
        }
    }
}

#[test]
fn activity_is_an_opt_in_closed_enum() -> io::Result<()> {
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"apiVersion":1,"id":"test","version":"1"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"agentActivity","params":{"state":"waiting"}}"#,
        "\n",
    );
    let mut state = Activity::Idle;
    session(
        input.as_bytes(),
        vec![],
        "test",
        "1",
        |_, _| unreachable!(),
        Some(&mut |value| state = value),
        None,
    )?;
    assert_eq!(state, Activity::Waiting);
    assert!(
        session(
            input.as_bytes(),
            vec![],
            "test",
            "1",
            |_, _| unreachable!(),
            None,
            None,
        )
        .is_err()
    );
    assert!(
        session(
            input.replace("waiting", "invalid").as_bytes(),
            vec![],
            "test",
            "1",
            |_, _| unreachable!(),
            Some(&mut |_| {}),
            None,
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn live_wire_extends_legacy_panel_without_altering_it() {
    let panel = || Panel {
        title: "Test".into(),
        body: String::new(),
        qr: None,
        actions: vec![],
    };
    let live = Live {
        bound_projects: vec![],
        busy: false,
        dashboard: None,
        poll: Some("tick".into()),
        expires_at: Some(1000),
        controls: vec![Control::Toggle {
            id: "enabled".into(),
            label: "On".into(),
            on: true,
        }],
    };
    let mut result = Reply::LivePanel(panel(), live).wire().unwrap();
    assert_eq!(
        result.as_object_mut().unwrap().remove("live").unwrap(),
        json!({"poll":"tick","expiresAt":1000,"controls":[{"type":"toggle","label":"On","id":"enabled","on":true}]})
    );
    // Optional inline/beside/copyValue/icon fields are omitted when empty and emitted when set.
    let rich_row = serde_json::to_value(DashboardRow {
        label: String::new(),
        value: "••••••".into(),
        action: None,
        copy: true,
        copy_value: Some("123456".into()),
        inline: vec!["mode".into()],
        status: None,
    })
    .unwrap();
    assert_eq!(rich_row["copy_value"], json!("123456"));
    assert_eq!(rich_row["inline"], json!(["mode"]));
    let plain_row = serde_json::to_value(DashboardRow::default()).unwrap();
    assert!(plain_row.get("copy_value").is_none());
    assert!(plain_row.get("inline").is_none());
    assert!(plain_row.get("status").is_none());
    let record = DashboardRow {
        status: Some(RowStatus::Online),
        ..Default::default()
    };
    assert_eq!(
        serde_json::to_value(record).unwrap()["status"],
        json!("online")
    );
    assert_eq!(
        serde_json::to_value(Dashboard::default()).unwrap(),
        json!({"sections":[]})
    );
    assert_eq!(result, Reply::Panel(panel()).wire().unwrap());
}
