//! Resolve placements from the current manifest, never from a plugin ID.
use super::{Command, Contributions, Item, Kind, Language, Operation, Panel, Shortcut, Status};
use crate::plugins::{
    Manifest,
    capabilities::{COMMANDS, DASHBOARD},
};
use anyhow::{Context, Result, ensure};

pub(crate) const CARD: &str = "plugin-card";

impl Contributions {
    pub(in crate::plugins) fn extended(&self) -> bool {
        self.commands
            .iter()
            .any(|c| c.icon.is_some() || matches!(c.action, Operation::OpenPanel(_)))
            || self.menus.iter().any(|m| {
                m.default_visible.is_some()
                    || m.order.is_some()
                    || matches!(
                        m.location.as_str(),
                        CARD | "palette" | "plugin-menu" | "sidebar"
                    )
            })
    }
}

impl Manifest {
    // Compatibility for already signed dashboards. Never infer a v2 mount.
    pub(in crate::plugins) fn legacy_panel(&self) -> Option<&Command> {
        if self.kind != Kind::Native || self.requests(COMMANDS) || !self.requests(DASHBOARD) {
            return None;
        }
        let bar = self.contributes.status_bar.as_ref()?;
        self.contributes
            .commands
            .iter()
            .find(|c| c.id == bar.command && !c.confirm && c.action == Operation::Native)
    }

    fn mounts(&self, location: &str) -> Vec<(i32, &Command)> {
        let c = &self.contributes;
        let command = |id: &str| c.commands.iter().find(|cmd| cmd.id == id);
        if location == "statusBar" {
            return c
                .status_bar
                .as_ref()
                .and_then(|s| command(&s.command))
                .map(|cmd| (0, cmd))
                .into_iter()
                .collect();
        }
        if !self.requests(COMMANDS) {
            return match location {
                CARD => self
                    .legacy_panel()
                    .map(|cmd| (0, cmd))
                    .into_iter()
                    .collect(),
                "palette" | "plugin-menu" => c.commands.iter().map(|cmd| (0, cmd)).collect(),
                _ => c
                    .commands
                    .iter()
                    .filter(|cmd| {
                        c.menus
                            .iter()
                            .any(|m| m.location == location && m.command == cmd.id)
                    })
                    .map(|cmd| (0, cmd))
                    .collect(),
            };
        }
        c.menus
            .iter()
            .filter(|m| m.location == location && m.default_visible != Some(false))
            .filter_map(|m| Some((m.order.unwrap_or_default(), command(&m.command)?)))
            .collect()
    }

    fn lazy(&self, cmd: &Command, location: &str) -> bool {
        matches!(&cmd.action, Operation::OpenPanel(p) if p.activation == "onDemand")
            || (location == CARD && self.legacy_panel() == Some(cmd))
    }

    pub(crate) fn has_lazy_card(&self) -> bool {
        self.mounts(CARD).iter().any(|(_, c)| self.lazy(c, CARD))
    }

    // Only legacy commands have an implicit detail button. The terminal
    // provider picker is independent from the plugin's command placements.
    pub(crate) fn detail_commands(&self) -> impl Iterator<Item = &Command> {
        let legacy = self.legacy_panel();
        let explicit = self.requests(COMMANDS);
        self.contributes.commands.iter().filter(move |c| {
            if explicit {
                c.terminal()
                    && !self.contributes.menus.iter().any(|m| {
                        m.location == CARD && m.command == c.id && m.default_visible != Some(false)
                    })
            } else {
                Some(*c) != legacy
            }
        })
    }

    pub(in crate::plugins) fn resolve(&self, shortcut: &Shortcut) -> Result<(&Command, bool)> {
        let cmd = self
            .contributes
            .commands
            .iter()
            .find(|c| c.id == shortcut.command)
            .context("命令已失效 / Command unavailable")?;
        let lazy = if let Some(location) = shortcut.location {
            ensure!(
                self.mounts(location).iter().any(|(_, c)| *c == cmd),
                "插件入口已变更 / Plugin entry changed"
            );
            self.lazy(cmd, location)
        } else {
            ensure!(
                !self.requests(COMMANDS) || cmd.terminal(),
                "命令未通过注册入口调用 / Missing plugin mount"
            );
            false
        };
        Ok((cmd, lazy))
    }
}

impl Item {
    fn mounted(&self, location: &'static str, lang: Language) -> Vec<(i32, Shortcut)> {
        if !self.enabled || matches!(self.status, Status::Disabled | Status::Blocked(_)) {
            return vec![];
        }
        let m = &self.manifest;
        m.mounts(location)
            .into_iter()
            .filter(|(_, cmd)| {
                self.active()
                    || (m.lazy(cmd, location) && (location == CARD || !self.needs_activity_grant()))
            })
            .map(|(order, cmd)| {
                let mut s = self.shortcut(cmd, lang);
                if m.requests(COMMANDS) || location == CARD {
                    s.location = Some(location);
                }
                if location == CARD && !m.requests(COMMANDS) {
                    s.title = lang.t("打开控制面板", "Open control panel").into();
                    s.glyph = crate::style::GEAR;
                } else if location == "statusBar"
                    && let Some(bar) = &m.contributes.status_bar
                {
                    s.status_action = Some(std::mem::take(&mut s.title));
                    s.title = if bar.setting.as_ref().is_some_and(|k| {
                        self.values.get(k).and_then(serde_json::Value::as_bool) == Some(false)
                    }) {
                        m.localized(
                            lang,
                            "status.offText",
                            bar.off_text.as_ref().unwrap_or(&bar.text),
                        )
                    } else {
                        m.localized(lang, "status.text", &bar.text)
                    }
                    .to_owned();
                }
                (order, s)
            })
            .collect()
    }

    pub(crate) fn has_shortcuts(&self, location: &str) -> bool {
        self.enabled
            && !matches!(self.status, Status::Disabled | Status::Blocked(_))
            && self.manifest.mounts(location).iter().any(|(_, cmd)| {
                self.active() || (!self.needs_activity_grant() && self.manifest.lazy(cmd, location))
            })
    }

    pub(crate) fn shortcuts_at(&self, location: &'static str, lang: Language) -> Vec<Shortcut> {
        sorted(self.mounted(location, lang))
    }

    pub(in crate::plugins) fn accepts(&self, cmd: &Shortcut) -> bool {
        self.enabled
            && !self.needs_activity_grant()
            && self.manifest.id == cmd.plugin
            && self.manifest.version == cmd.version
            && !matches!(self.status, Status::Blocked(_) | Status::Disabled)
            && self
                .manifest
                .resolve(cmd)
                .is_ok_and(|(_, lazy)| self.active() || lazy)
    }
}

fn sorted(mut entries: Vec<(i32, Shortcut)>) -> Vec<Shortcut> {
    entries.sort_by_key(|(order, _)| *order);
    entries.into_iter().map(|(_, s)| s).collect()
}

impl Panel {
    pub(crate) fn commands_at(&self, location: &'static str, lang: Language) -> Vec<Shortcut> {
        sorted(
            self.items
                .iter()
                .flat_map(|i| i.mounted(location, lang))
                .collect(),
        )
    }
}
