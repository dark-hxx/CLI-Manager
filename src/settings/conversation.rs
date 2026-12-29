//! 对话模式的设置。它曾由附带的插件提供，首次启动时把当时的选择带过来。
use super::general::{group, separator, setting};
use crate::{plugins::bundled, style::*, workspace::Workspace};
use gpui::{Context, Div, prelude::*, px};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Conversation {
    pub enabled: bool,
    /// 没有手动切换过的终端默认显示对话。
    pub start: bool,
    pub thinking: bool,
    pub pet: bool,
    /// 对话正文和输入框的最大宽度。
    pub width: ConversationWidth,
    /// 工作途中发送的消息先排队；关闭后插队。
    pub queue: bool,
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            enabled: true,
            start: true,
            thinking: true,
            pet: true,
            width: ConversationWidth::Wide,
            queue: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConversationWidth {
    Standard,
    #[default]
    Wide,
    Full,
}

impl Conversation {
    /// 新开的终端先显示对话。
    pub(crate) fn starts(self) -> bool {
        self.enabled && self.start
    }

    /// 从插件带过来的选择；没装过插件时返回 None。停用或卸载过的保持关闭。
    pub(crate) fn from_plugin(data: &Path) -> Option<Self> {
        let old = bundled::former(data)?;
        let read = |key: &str| {
            old.values
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true)
        };
        Some(Self {
            enabled: old.enabled,
            start: read("startInChat"),
            thinking: read("showThinking"),
            pet: read("showPet"),
            width: Self::default().width,
            queue: read("queueWhileBusy"),
        })
    }
}

#[test]
fn it_is_on_by_default_and_saved_only_once_touched() -> anyhow::Result<()> {
    use super::Appearance;
    let mut a: Appearance = serde_json::from_str("{}")?;
    assert_eq!(a.conversation(), Conversation::default());
    assert!(a.conversation().starts());
    assert!(serde_json::to_value(&a)?.get("conversation").is_none());

    // 以后新增的开关，旧设置里没有时用默认值。
    a.conversation_mut().pet = false;
    let mut raw = serde_json::to_value(&a)?;
    raw["conversation"].as_object_mut().unwrap().remove("queue");
    let a: Appearance = serde_json::from_value(raw)?;
    assert!(!a.conversation().pet && a.conversation().queue);
    Ok(())
}

impl Workspace {
    fn conversation_switch(
        &self,
        id: &'static str,
        (title, description): (&'static str, &'static str),
        field: fn(&mut Conversation) -> &mut bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let on = *field(&mut self.prefs.appearance.conversation());
        setting(title, description, p).child(self.preference_switch(
            id,
            on,
            p,
            move |ui, _| *field(ui.prefs.appearance.conversation_mut()) = !on,
            cx,
        ))
    }

    pub(super) fn conversation_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        let general = col().child(self.conversation_switch(
            "conversation-enabled",
            (
                self.t("启用对话模式", "Enable conversation mode"),
                self.t(
                    "用对话方式查看和操作 Claude Code、Codex 与 Antigravity CLI 终端。关闭后只显示终端，不影响正在运行的 CLI。",
                    "Read and drive Claude Code, Codex and Antigravity CLI terminals as a conversation. When off, only the terminal is shown and running CLIs are not affected.",
                ),
            ),
            |v| &mut v.enabled,
            p,
            cx,
        ));
        let page = col().gap(px(20.)).min_w_0();
        if !self.prefs.appearance.conversation().enabled {
            return page.child(group(self.t("基本", "General"), p, general));
        }
        page.child(group(
            self.t("基本", "General"),
            p,
            general
                .child(separator(p))
                .child(self.conversation_switch(
                    "conversation-start",
                    (
                        self.t("默认显示对话", "Start in conversation"),
                        self.t(
                            "只影响还没有手动切换过的终端，随时可在右上角切换。",
                            "Applies to terminals you have not switched yourself. Switch at any time in the top right corner.",
                        ),
                    ),
                    |v| &mut v.start,
                    p,
                    cx,
                )),
        ))
        .child(group(
            self.t("显示", "Display"),
            p,
            col()
                .child(self.conversation_switch(
                    "conversation-thinking",
                    (self.t("显示思考过程", "Show thinking"), ""),
                    |v| &mut v.thinking,
                    p,
                    cx,
                ))
                .child(separator(p))
                .child(self.conversation_switch(
                    "conversation-pet",
                    (
                        self.t("显示像素小宠物", "Show the pixel companion"),
                        self.t(
                            "在输入框上散步，工作时推着状态胶囊走，需要你回答时招手。",
                            "Walks on the input box, pushes the status pill while the CLI works and waves when it needs an answer.",
                        ),
                    ),
                    |v| &mut v.pet,
                    p,
                    cx,
                ))
                .child(separator(p))
                .child(self.conversation_width_picker(p, cx)),
        ))
        .child(group(
            self.t("输入", "Input"),
            p,
            col().child(self.conversation_switch(
                "conversation-queue",
                (
                    self.t("工作途中发送的消息先排队", "Queue messages sent during a turn"),
                    self.t(
                        "本轮结束后按顺序发出。关闭后会立即交给 CLI。",
                        "Sends them in order after the turn ends. When off, they go to the CLI right away.",
                    ),
                ),
                |v| &mut v.queue,
                p,
                cx,
            )),
        ))
    }

    fn conversation_width_picker(&self, p: Theme, cx: &Context<Self>) -> Div {
        let current = self.prefs.appearance.conversation().width;
        setting(
            self.t("内容宽度", "Content width"),
            self.t(
                "调整对话正文和输入框的留白；窄窗口仍会自动收紧。",
                "Adjust the margins around the conversation and composer; narrow windows still tighten automatically.",
            ),
            p,
        )
        .child(p.segmented().children(
            [
                (ConversationWidth::Standard, self.t("标准", "Standard")),
                (ConversationWidth::Wide, self.t("宽屏", "Wide")),
                (ConversationWidth::Full, self.t("最大", "Maximum")),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (width, label))| {
                p.segment(("conversation-width", index), label, current == width)
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if !ui.provider_writable(cx) || current == width {
                            return;
                        }
                        ui.prefs.appearance.conversation_mut().width = width;
                        ui.save();
                        cx.notify();
                    }))
            }),
        ))
    }
}
