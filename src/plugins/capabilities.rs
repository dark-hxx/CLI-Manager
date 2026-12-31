//! v1 additions are opt-in: legacy sidecars must never see an unsolicited method.
use super::{AGENT_ACTIVITY, Kind, Manifest};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) const ACTIVITY: &str = "agent.activity.v1";
pub(super) const CONTEXT: &str = "host.context.v1";
pub(super) const PRESENTATION: &str = "ui.presentation.v1";
const SHARE: &str = "agent.activity";
pub(super) const COMMANDS: &str = "commands.v2";
pub(super) const TERMINAL: &str = "terminal.provider.v1";
pub(crate) const REMOTE_BRIDGE: &str = "remote.bridge.v1";
pub(crate) const REMOTE_WORKSPACE: &str = "remote.workspace.v1";
pub(crate) const TERMINAL_V2: &str = "terminal.provider.v2";
pub(crate) const REMOTE_TELEMETRY: &str = "remote.telemetry.v1";
/// 对话模式曾由插件开启，现已内置。仍认得这个名字，好说明为什么不能再装。
const CONVERSATION: &str = "terminal.conversation.v1";
/// 主题包：`contributes.themes` 里的颜色由宿主读取，用于界面、代码高亮和终端。
pub(super) const THEMES: &str = "ui.themes.v1";
pub(super) const LIVE: &str = "ui.panel.live.v1";
pub(super) const PATH_PICKER: &str = "ui.panel.path.v1";
pub(super) const PANEL: &str = "ui.panel.v1";
pub(super) const INLINE: &str = "ui.panel.inline.v1";
pub(super) const DASHBOARD: &str = "ui.panel.dashboard.v1";
pub(super) const ROWS: &str = "ui.panel.rows.v1";
/// 记录行可就地改名（行内输入框），且放宽到每张卡 32 行、控件和按钮合计 200 个。
pub(super) const RECORDS: &str = "ui.panel.records.v1";
pub(super) const UPGRADE: &str = "component.upgrade.v1";
pub(super) const PACKAGE: &str = "component.package.v1";
pub(super) const MANAGED: &str = "runtime.component.v2";
pub(super) const LEGACY_MANAGED: &str = "runtime.component.v1";
pub(super) const SELECTION: &str = "workspace.selection.v1";
pub(super) const PROJECTS: &str = "workspace.projects.v1";
/// 替已配对的设备修改本机项目树；另需用户在插件设置里授权。
pub(super) const WRITE_PROJECTS: &str = "workspace.projects.write.v1";
pub(super) const BINDING: &str = "workspace.binding.v1";

pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        ACTIVITY
            | TERMINAL
            | REMOTE_BRIDGE
            | REMOTE_WORKSPACE
            | TERMINAL_V2
            | REMOTE_TELEMETRY
            | THEMES
            | LIVE
            | PATH_PICKER
            | PANEL
            | DASHBOARD
            | ROWS
            | RECORDS
            | INLINE
            | MANAGED
            | LEGACY_MANAGED
            | PACKAGE
            | UPGRADE
            | SELECTION
            | PROJECTS
            | WRITE_PROJECTS
            | BINDING
            | PRESENTATION
            | "ui.locales.v1"
            | "ui.icons.v1"
            | super::events::AGENT
            | super::services::CAPABILITY
            | "ui.menu.v1"
            | "ui.confirm.v1"
            | CONTEXT
            | "commands.v1"
            | COMMANDS
            | "settings.form.v1"
            | "settings.boolean.v1"
            | "menus.context.v1"
            | "statusbar.v1"
    )
}

fn valid(name: &str) -> bool {
    let Some((base, version)) = name.rsplit_once(".v") else {
        return false;
    };
    name.len() <= 64
        && version
            .parse::<u16>()
            .is_ok_and(|v| v > 0 && v.to_string() == version)
        && base.split('.').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

impl Manifest {
    pub(crate) fn requests(&self, name: &str) -> bool {
        self.requires
            .iter()
            .chain(&self.optional)
            .any(|k| k == name)
    }

    pub(crate) fn shares_activity(&self) -> bool {
        self.permissions.iter().any(|k| k == SHARE)
            || self
                .contributes
                .settings
                .iter()
                .any(|s| s.key == AGENT_ACTIVITY)
    }

    pub(crate) fn writes_projects(&self) -> bool {
        self.requests(WRITE_PROJECTS)
    }

    pub(crate) fn needs_grant(&self, granted: bool) -> bool {
        self.requires
            .iter()
            .any(|k| k == ACTIVITY || k == super::events::AGENT)
            && !granted
    }

    pub(super) fn validate_declarations(&self) -> Result<()> {
        let mut seen = HashSet::new();
        ensure!(
            self.requires.len() + self.optional.len() <= 24
                && self
                    .requires
                    .iter()
                    .chain(&self.optional)
                    .all(|v| valid(v) && seen.insert(v)),
            "能力名无效或重复 / Invalid or duplicate capability"
        );
        ensure!(
            !self.requests(PRESENTATION) || self.requests(CONTEXT),
            "展示快照需要 host.context.v1 / Presentation requires host.context.v1"
        );
        ensure!(
            !self.requests(super::events::AGENT)
                || (self.requests(CONTEXT) && self.requests(ACTIVITY)),
            "事件需声明 host.context.v1 和 agent.activity.v1 / Missing event dependencies"
        );
        ensure!(
            !self.requests(PATH_PICKER) || self.requests(LIVE),
            "Path controls require live panels"
        );
        ensure!(
            !self.requests(LIVE) || self.requests(PANEL),
            "动态面板需要 ui.panel.v1 / Missing panel capability"
        );
        ensure!(
            !self.requests(PROJECTS) || (self.requests(BINDING) && self.requests(PANEL)),
            "Project exchange requires binding and panel"
        );
        ensure!(
            !self.requests(WRITE_PROJECTS) || self.requests(REMOTE_WORKSPACE),
            "Project editing requires a remote workspace"
        );
        ensure!(
            !self.requests(PACKAGE)
                || [PACKAGE, PANEL, super::services::CAPABILITY]
                    .iter()
                    .all(|key| self.requires.iter().any(|s| s == key)),
            "Component packages require a panel and services"
        );
        ensure!(
            !self.requests(MANAGED)
                || [MANAGED, PANEL, super::services::CAPABILITY]
                    .iter()
                    .all(|key| self.requires.iter().any(|s| s == key)),
            "Local service operations require a panel and services"
        );
        ensure!(
            !self.requests(LEGACY_MANAGED) || self.requests(PANEL),
            "Component management requires a panel"
        );
        ensure!(
            !self.requests(DASHBOARD) || self.requests(LIVE),
            "Dashboard requires live panel"
        );
        ensure!(
            !self.requests(ROWS) || self.requests(DASHBOARD),
            "Rows require dashboard"
        );
        ensure!(
            !self.requests(INLINE)
                || (self.requires.iter().any(|key| key == INLINE)
                    && self.requires.iter().any(|key| key == DASHBOARD)),
            "Inline interactions require a mandatory dashboard"
        );
        ensure!(
            !self.requests(SELECTION)
                || [SELECTION, INLINE, PROJECTS]
                    .iter()
                    .all(|name| self.requires.iter().any(|k| k == name)),
            "Workspace selection requires mandatory projects and inline panels"
        );
        let native = self.kind == Kind::Native;
        let required = |name| self.requires.iter().any(|k| k == name);
        ensure!(
            !self.optional.iter().any(|k| k == COMMANDS)
                && (!self.contributes.extended() || required(COMMANDS)),
            "扩展命令需声明必需能力 commands.v2 / Missing commands.v2"
        );
        ensure!(
            !self
                .contributes
                .commands
                .iter()
                .any(|c| matches!(c.action, super::contributions::Operation::OpenPanel(_)))
                || (native && required(PANEL) && required(super::services::CAPABILITY)),
            "打开面板需声明面板和宿主服务 / Panel actions require panel and host services"
        );
        ensure!(
            !self.requests(PANEL) || self.requests(super::services::CAPABILITY),
            "插件面板需声明 host.services.v1 / Missing host services"
        );
        ensure!(
            !self.requests(BINDING)
                || (native
                    && (self.requires.iter().any(|k| k == TERMINAL) || self.requests(PANEL))),
            "项目绑定需要原生面板或终端 / Binding requires a native panel or terminal"
        );
        // 只写进可选能力时，缺少它的宿主会留下一个没有作用的命令。
        ensure!(
            !self.optional.iter().any(|k| k == CONVERSATION)
                && (self.kind != Kind::Resource || !self.requests(CONVERSATION))
                && (required(CONVERSATION)
                    || !self
                        .contributes
                        .commands
                        .iter()
                        .any(|c| matches!(c.action, super::contributions::Operation::View(_)))),
            "对话视图需声明必需能力 terminal.conversation.v1 / Missing terminal.conversation.v1"
        );
        ensure!(
            !self.optional.iter().any(|k| k == THEMES)
                && (required(THEMES) || self.contributes.themes.is_empty()),
            "主题包需声明必需能力 ui.themes.v1 / Missing ui.themes.v1"
        );
        let terminal = self
            .contributes
            .commands
            .iter()
            .any(|c| matches!(c.action, super::contributions::Operation::Terminal));
        ensure!(
            !self.optional.iter().any(|k| k == TERMINAL)
                && self.requires.iter().any(|k| k == TERMINAL) == terminal
                && (!terminal || native),
            "终端命令必须由原生插件声明必需能力 terminal.provider.v1 / Invalid terminal provider"
        );
        ensure!(
            native
                || !(self.requests(CONTEXT)
                    || self.requests(ACTIVITY)
                    || self.requests(super::services::CAPABILITY)
                    || self.requests(REMOTE_BRIDGE)
                    || self.requests(REMOTE_WORKSPACE)
                    || self.requests(TERMINAL_V2)
                    || self.requests(REMOTE_TELEMETRY)),
            "此能力仅限原生插件 / Native capability on data-only plugin"
        );
        for remote in [
            REMOTE_BRIDGE,
            REMOTE_WORKSPACE,
            TERMINAL_V2,
            REMOTE_TELEMETRY,
        ] {
            ensure!(
                !self.optional.iter().any(|k| k == remote),
                "远程协议能力必须列为必需能力 / Remote capability must be in requires: {remote}"
            );
        }
        ensure!(
            !required(REMOTE_BRIDGE) || required(CONTEXT),
            "remote.bridge.v1 需要必需能力 host.context.v1 / remote.bridge.v1 requires host.context.v1"
        );
        ensure!(
            !required(REMOTE_WORKSPACE)
                || (required(REMOTE_BRIDGE) && required(super::services::CAPABILITY)),
            "remote.workspace.v1 需要必需能力 remote.bridge.v1 和 host.services.v1 / remote.workspace.v1 requires remote.bridge.v1 and host.services.v1"
        );
        ensure!(
            !required(TERMINAL_V2) || required(REMOTE_BRIDGE),
            "terminal.provider.v2 需要必需能力 remote.bridge.v1 / terminal.provider.v2 requires remote.bridge.v1"
        );
        ensure!(
            !required(REMOTE_TELEMETRY)
                || (required(REMOTE_BRIDGE) && required(REMOTE_WORKSPACE) && required(TERMINAL_V2)),
            "remote.telemetry.v1 需要必需能力 remote.bridge.v1、remote.workspace.v1 和 terminal.provider.v2 / remote.telemetry.v1 requires remote.bridge.v1, remote.workspace.v1 and terminal.provider.v2"
        );
        ensure!(
            (self.permissions.is_empty() && !self.requests(ACTIVITY))
                || (self.requests(ACTIVITY) && self.permissions == [SHARE]),
            "权限不支持或与能力声明不一致 / Unsupported or mismatched permission"
        );
        // v1.0 sidecars used a reserved boolean switch without a capability block.
        ensure!(
            !self.shares_activity() || self.requests(ACTIVITY) || seen.is_empty(),
            "请显式声明 agent.activity.v1 与 agent.activity 权限 / Declare activity capability and permission"
        );
        Ok(())
    }

    pub(crate) fn compatible(&self) -> Result<()> {
        ensure!(
            self.api_version == 1,
            "插件 API {} 不兼容，当前为 1 / Incompatible API version",
            self.api_version
        );
        let version = semver::Version::parse(env!("CARGO_PKG_VERSION"))?;
        if !self.meta.min_host.is_empty() {
            ensure!(
                version
                    .cmp_precedence(&semver::Version::parse(&self.meta.min_host)?)
                    .is_ge(),
                "需要主程序 {} 或以上 / Newer host required",
                self.meta.min_host
            );
        }
        if !self.meta.max_host.is_empty() {
            ensure!(
                version
                    .cmp_precedence(&semver::Version::parse(&self.meta.max_host)?)
                    .is_le(),
                "仅支持主程序 {} 或更早版本 / Host too new",
                self.meta.max_host
            );
        }
        let missing: Vec<_> = self
            .requires
            .iter()
            .filter(|k| !supports(k))
            .map(String::as_str)
            .collect();
        ensure!(
            !missing.contains(&CONVERSATION),
            "对话模式已经内置，不需要再安装插件 / Conversation mode is built in; no plugin needed"
        );
        ensure!(
            missing.is_empty(),
            "此构建缺少必需能力，请升级主程序或更换插件版本 / Missing required capabilities: {}",
            missing.join(", ")
        );
        Ok(())
    }

    pub(super) fn context(
        &self,
        granted: bool,
        ui: Option<&super::presentation::Presentation>,
    ) -> Result<Value> {
        let (available, missing): (Vec<_>, Vec<_>) = self
            .requires
            .iter()
            .chain(&self.optional)
            .partition(|s| supports(s));
        let permissions = if granted && self.shares_activity() {
            vec![SHARE]
        } else {
            vec![]
        };
        let mut context = json!({"apiVersion":1,"hostVersion":env!("CARGO_PKG_VERSION"),"platform":super::package::target(),
            "available":available,"unavailable":missing,"granted":permissions});
        if self.requests(PRESENTATION) {
            let ui = ui.ok_or_else(|| anyhow::anyhow!("缺少界面上下文 / Missing UI context"))?;
            context["presentation"] = ui.snapshot();
        }
        Ok(context)
    }
}
