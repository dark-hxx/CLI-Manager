//! 对话模式的设置。它曾由附带的插件提供，首次启动时把当时的选择带过来。
use super::general::{group, separator, setting};
use crate::{plugins::bundled, settings::mix, style::*, workspace::Workspace};
use gpui::{Context, Div, FontWeight, Stateful, div, prelude::*, px, relative, rgb};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(crate) const MIN_CUSTOM_WIDTH: u16 = 520;
pub(crate) const MAX_CUSTOM_WIDTH: u16 = 3200;
pub(crate) const DEFAULT_CUSTOM_WIDTH: u16 = 1160;
pub(crate) const FOOTER_SLOTS: usize = 5;

/// 对话底部外置状态条的可选组件类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FooterCategory {
    Speed,
    Usage,
    Workspace,
    Session,
}

impl FooterCategory {
    pub(crate) const ALL: [Self; 4] = [Self::Speed, Self::Usage, Self::Workspace, Self::Session];

    pub(crate) fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Speed, true) => "速度与耗时",
            (Self::Speed, false) => "Speed & timing",
            (Self::Usage, true) => "上下文与 Token",
            (Self::Usage, false) => "Context & tokens",
            (Self::Workspace, true) => "Git 与环境",
            (Self::Workspace, false) => "Git & environment",
            (Self::Session, true) => "会话与协作",
            (Self::Session, false) => "Session & tasks",
        }
    }
}

/// 对话模式输入卡下方外置状态条的固定槽位可选项。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FooterItem {
    #[default]
    Hidden,
    // 速度与耗时
    OutputSpeed,
    TurnDuration,
    SessionDuration,
    // 上下文与 Token
    ContextWindow,
    ContextRemaining,
    ContextExact,
    SessionTokens,
    InputOutputTokens,
    CacheRate,
    SessionCost,
    ProjectToday,
    // Git 与工作区环境
    GitBranch,
    GitDiff,
    GitDirtyFiles,
    Environment,
    ProjectDir,
    // 会话、任务与协作
    TurnCount,
    ToolCalls,
    TaskProgress,
    ActiveSubagents,
    Provider,
    SessionId,
}

/// 推荐默认 5 槽位组合：左侧胶囊（分支 + 改动）· 右侧胶囊（输出速率 + 缓存命中 + 上下文圆环）。
pub(crate) const DEFAULT_FOOTER_SLOTS: [FooterItem; FOOTER_SLOTS] = [
    FooterItem::GitBranch,
    FooterItem::GitDiff,
    FooterItem::OutputSpeed,
    FooterItem::CacheRate,
    FooterItem::ContextWindow,
];

impl FooterItem {
    pub(crate) const ALL: &'static [Self] = &[
        Self::OutputSpeed,
        Self::TurnDuration,
        Self::SessionDuration,
        Self::ContextWindow,
        Self::ContextRemaining,
        Self::ContextExact,
        Self::SessionTokens,
        Self::InputOutputTokens,
        Self::CacheRate,
        Self::SessionCost,
        Self::ProjectToday,
        Self::GitBranch,
        Self::GitDiff,
        Self::GitDirtyFiles,
        Self::Environment,
        Self::ProjectDir,
        Self::TurnCount,
        Self::ToolCalls,
        Self::TaskProgress,
        Self::ActiveSubagents,
        Self::Provider,
        Self::SessionId,
    ];

    pub(crate) fn category(self) -> Option<FooterCategory> {
        Some(match self {
            Self::Hidden => return None,
            Self::OutputSpeed | Self::TurnDuration | Self::SessionDuration => FooterCategory::Speed,
            Self::ContextWindow
            | Self::ContextRemaining
            | Self::ContextExact
            | Self::SessionTokens
            | Self::InputOutputTokens
            | Self::CacheRate
            | Self::SessionCost
            | Self::ProjectToday => FooterCategory::Usage,
            Self::GitBranch
            | Self::GitDiff
            | Self::GitDirtyFiles
            | Self::Environment
            | Self::ProjectDir => FooterCategory::Workspace,
            Self::TurnCount
            | Self::ToolCalls
            | Self::TaskProgress
            | Self::ActiveSubagents
            | Self::Provider
            | Self::SessionId => FooterCategory::Session,
        })
    }

    pub(crate) fn label(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Hidden, true) => "隐藏（留空）",
            (Self::Hidden, false) => "Hidden (empty)",
            (Self::OutputSpeed, true) => "输出速率 (tok/s)",
            (Self::OutputSpeed, false) => "Output speed (tok/s)",
            (Self::TurnDuration, true) => "本轮 / 上轮耗时",
            (Self::TurnDuration, false) => "Turn duration",
            (Self::SessionDuration, true) => "会话时长",
            (Self::SessionDuration, false) => "Session duration",
            (Self::ContextWindow, true) => "上下文窗口",
            (Self::ContextWindow, false) => "Context window",
            (Self::ContextRemaining, true) => "剩余上下文",
            (Self::ContextRemaining, false) => "Context remaining",
            (Self::ContextExact, true) => "上下文数值",
            (Self::ContextExact, false) => "Context tokens",
            (Self::SessionTokens, true) => "会话总 Token",
            (Self::SessionTokens, false) => "Session tokens",
            (Self::InputOutputTokens, true) => "输入 / 输出 Token",
            (Self::InputOutputTokens, false) => "Input / output tokens",
            (Self::CacheRate, true) => "缓存命中率",
            (Self::CacheRate, false) => "Cache hit rate",
            (Self::SessionCost, true) => "会话预估费用",
            (Self::SessionCost, false) => "Session est. cost",
            (Self::ProjectToday, true) => "今日项目用量",
            (Self::ProjectToday, false) => "Project today",
            (Self::GitBranch, true) => "当前 Git 分支",
            (Self::GitBranch, false) => "Git branch",
            (Self::GitDiff, true) => "代码增删行数",
            (Self::GitDiff, false) => "Git diff lines",
            (Self::GitDirtyFiles, true) => "未提交文件数",
            (Self::GitDirtyFiles, false) => "Dirty files",
            (Self::Environment, true) => "执行环境徽章",
            (Self::Environment, false) => "Environment badge",
            (Self::ProjectDir, true) => "当前项目 / 目录",
            (Self::ProjectDir, false) => "Project / directory",
            (Self::TurnCount, true) => "消息 / 轮次统计",
            (Self::TurnCount, false) => "Turns & messages",
            (Self::ToolCalls, true) => "工具调用次数",
            (Self::ToolCalls, false) => "Tool calls",
            (Self::TaskProgress, true) => "任务清单进度",
            (Self::TaskProgress, false) => "Task progress",
            (Self::ActiveSubagents, true) => "活跃子代理",
            (Self::ActiveSubagents, false) => "Active subagents",
            (Self::Provider, true) => "供应商 / 通道",
            (Self::Provider, false) => "Provider / route",
            (Self::SessionId, true) => "会话 ID 缩写",
            (Self::SessionId, false) => "Session ID",
        }
    }

    pub(crate) fn description(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Hidden, true) => "此槽位不显示任何标识",
            (Self::Hidden, false) => "Leave this slot empty",
            (Self::OutputSpeed, true) => "最近一轮真实模型输出速率，自动扣除工具执行耗时",
            (Self::OutputSpeed, false) => "Recent model output rate excluding tool execution time",
            (Self::TurnDuration, true) => "工作中实时计时，空闲显示上一轮总耗时",
            (Self::TurnDuration, false) => "Live timer while running; last turn duration when idle",
            (Self::SessionDuration, true) => "当前会话自启动以来的累计时长",
            (Self::SessionDuration, false) => "Elapsed time since this session started",
            (Self::ContextWindow, true) => "圆环占比，悬停看上下文构成，点击一键 /compact",
            (Self::ContextWindow, false) => "Pie ring; hover for breakdown, click to /compact",
            (Self::ContextRemaining, true) => "当前上下文窗口剩余百分比",
            (Self::ContextRemaining, false) => "Remaining share of the context window",
            (Self::ContextExact, true) => "以数字直接显示当前上下文与窗口上限",
            (Self::ContextExact, false) => "Numeric context used and window limit",
            (Self::SessionTokens, true) => "当前会话累计 Token 总量（含缓存），悬停看拆分",
            (Self::SessionTokens, false) => "Cumulative tokens in this session including cache",
            (Self::InputOutputTokens, true) => "当前会话累计输入与输出 Token",
            (Self::InputOutputTokens, false) => "Cumulative input and output tokens",
            (Self::CacheRate, true) => "输入缓存命中比例，悬停看缓存读取与写入量",
            (Self::CacheRate, false) => "Prompt cache hit ratio with read/write details",
            (Self::SessionCost, true) => "按本地价格表估算的本会话花费",
            (Self::SessionCost, false) => "Estimated session cost using local model pricing",
            (Self::ProjectToday, true) => "当前项目目录今日 Token 汇总",
            (Self::ProjectToday, false) => "Today's total tokens for this project directory",
            (Self::GitBranch, true) => "当前分支名称，点击打开右侧 Git 面板",
            (Self::GitBranch, false) => "Current Git branch; click to open the Git panel",
            (Self::GitDiff, true) => "工作区与暂存区代码增删总行数，点击看变更",
            (Self::GitDiff, false) => "Working + staged added/removed lines; click for Git",
            (Self::GitDirtyFiles, true) => "未提交变更文件计数，点击看变更",
            (Self::GitDirtyFiles, false) => "Count of modified or untracked files",
            (Self::Environment, true) => "WSL / SSH 远程环境标识（本机默认隐藏）",
            (Self::Environment, false) => "WSL / SSH badge (hidden on local default)",
            (Self::ProjectDir, true) => "当前会话所属项目或目录名",
            (Self::ProjectDir, false) => "Active project or working directory name",
            (Self::TurnCount, true) => "本会话对话轮次，悬停看用户/助手/工具数",
            (Self::TurnCount, false) => "Conversation turns with user/assistant/tool counts",
            (Self::ToolCalls, true) => "本会话工具调用总次数，悬停看高频工具",
            (Self::ToolCalls, false) => "Total tool invocations in this session",
            (Self::TaskProgress, true) => "CLI 内置任务清单完成进度（无任务时隐藏）",
            (Self::TaskProgress, false) => "Built-in CLI task progress (hidden when empty)",
            (Self::ActiveSubagents, true) => "正在运行的子代理数量，点击跳转子代理视图",
            (Self::ActiveSubagents, false) => "Running subagents; click to toggle subagent view",
            (Self::Provider, true) => "当前终端使用的供应商或官方通道",
            (Self::Provider, false) => "Active provider or official route for this tab",
            (Self::SessionId, true) => "原生会话 ID 缩写，点击复制完整 sessionId",
            (Self::SessionId, false) => "Short native session ID; click to copy full ID",
        }
    }

    pub(crate) fn icon(self) -> &'static str {
        match self {
            Self::Hidden => "EyeOff",
            Self::OutputSpeed => "Zap",
            Self::TurnDuration => "Clock",
            Self::SessionDuration => "History",
            Self::ContextWindow => "Gauge",
            Self::ContextRemaining => "Layers",
            Self::ContextExact => "Database",
            Self::SessionTokens => "Coins",
            Self::InputOutputTokens => "ArrowLeftRight",
            Self::CacheRate => "Sparkles",
            Self::SessionCost => "CircleDollarSign",
            Self::ProjectToday => "StatCalendar",
            Self::GitBranch => "GitBranch",
            Self::GitDiff => "Code2",
            Self::GitDirtyFiles => "FileText",
            Self::Environment => "Server",
            Self::ProjectDir => "FolderOpen",
            Self::TurnCount => "MessageSquare",
            Self::ToolCalls => "StatTools",
            Self::TaskProgress => "ClipboardList",
            Self::ActiveSubagents => "Bot",
            Self::Provider => "Globe",
            Self::SessionId => "Hash",
        }
    }

    pub(crate) fn sample(self, chinese: bool) -> &'static str {
        match (self, chinese) {
            (Self::Hidden, _) => "",
            (Self::OutputSpeed, _) => "86 tok/s",
            (Self::TurnDuration, _) => "13.4s",
            (Self::SessionDuration, _) => "4m 34s",
            (Self::ContextWindow, _) => "63%",
            (Self::ContextRemaining, true) => "37% 剩余",
            (Self::ContextRemaining, false) => "37% left",
            (Self::ContextExact, _) => "126K / 200K",
            (Self::SessionTokens, _) => "128.4K",
            (Self::InputOutputTokens, _) => "↑37.9K ↓1.4K",
            (Self::CacheRate, true) => "88% 缓存",
            (Self::CacheRate, false) => "88% cache",
            (Self::SessionCost, _) => "$0.18",
            (Self::ProjectToday, true) => "今日 4.5M",
            (Self::ProjectToday, false) => "Today 4.5M",
            (Self::GitBranch, _) => "clim-gpui",
            (Self::GitDiff, _) => "+42 -8",
            (Self::GitDirtyFiles, true) => "4 改动",
            (Self::GitDirtyFiles, false) => "4 files",
            (Self::Environment, _) => "WSL",
            (Self::ProjectDir, _) => "CLI-Manager",
            (Self::TurnCount, true) => "6 轮",
            (Self::TurnCount, false) => "6 turns",
            (Self::ToolCalls, true) => "18 次",
            (Self::ToolCalls, false) => "18 tools",
            (Self::TaskProgress, _) => "3/5",
            (Self::ActiveSubagents, true) => "2 子代理",
            (Self::ActiveSubagents, false) => "2 agents",
            (Self::Provider, _) => "Tap Code",
            (Self::SessionId, _) => "#65d94b",
        }
    }

    pub(crate) fn needs_report(self) -> bool {
        matches!(
            self,
            Self::ContextWindow
                | Self::ContextRemaining
                | Self::ContextExact
                | Self::SessionTokens
                | Self::InputOutputTokens
                | Self::CacheRate
                | Self::SessionCost
                | Self::TurnCount
                | Self::ToolCalls
        )
    }

    pub(crate) fn needs_composition(self) -> bool {
        matches!(self, Self::ContextWindow)
    }

    pub(crate) fn needs_daily(self) -> bool {
        matches!(self, Self::ProjectToday)
    }

    pub(crate) fn needs_git(self) -> bool {
        matches!(self, Self::GitBranch | Self::GitDiff | Self::GitDirtyFiles)
    }
}

fn read_footer_slots<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<[FooterItem; FOOTER_SLOTS], D::Error> {
    let raw = Vec::<serde_json::Value>::deserialize(d)?;
    let mut slots = DEFAULT_FOOTER_SLOTS;
    for (slot, value) in slots.iter_mut().zip(raw.into_iter()) {
        *slot = serde_json::from_value(value).unwrap_or(FooterItem::Hidden);
    }
    Ok(slots)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChatWidth {
    Narrow,
    #[default]
    Standard,
    Wide,
    Custom,
}

impl ChatWidth {
    /// 根据可用窗格宽度与自定义值计算内容栏最大宽度。
    pub(crate) fn resolve(self, pane: f32, custom_width: u16) -> f32 {
        match self {
            Self::Narrow => {
                if pane <= 0. {
                    820.
                } else {
                    (pane * 0.84).clamp(820., 980.)
                }
            }
            Self::Standard => {
                if pane <= 0. {
                    860.
                } else {
                    (pane * 0.86).clamp(860., 1560.)
                }
            }
            Self::Wide => {
                if pane > 0. {
                    pane
                } else {
                    1560.
                }
            }
            Self::Custom => f32::from(custom_width.clamp(MIN_CUSTOM_WIDTH, MAX_CUSTOM_WIDTH)),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProcessDensity {
    Concise,
    #[default]
    Standard,
    Detailed,
}

impl ProcessDensity {
    pub(crate) fn shows_thinking(self) -> bool {
        self != Self::Concise
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ConversationWire", into = "ConversationWire")]
pub(crate) struct Conversation {
    pub enabled: bool,
    /// 没有手动切换过的终端默认显示对话。
    pub start: bool,
    /// 对话栏整体阅读宽度。
    pub width: ChatWidth,
    /// 自定义宽度（像素，仅在 `width == ChatWidth::Custom` 时使用）。
    pub custom_width: u16,
    /// 工具与思考信息密度（整合原 thinking 开关）。
    pub density: ProcessDensity,
    /// 进入对话视图时临时收起右侧实时统计栏。
    pub focus_hide_stats: bool,
    /// 全部任务完成且本轮空闲时自动隐藏底部任务栏。
    pub auto_hide_done_tasks: bool,
    pub pet: bool,
    /// 工作途中发送的消息先排队；关闭后插队。
    pub queue: bool,
    /// 审批模式仅显示带色盾牌图标（悬停看模式名），省出输入卡横向空间。
    pub compact_mode_badge: bool,
    /// 在输入卡「+」按钮旁显示提示词模板快捷按钮。
    pub quick_template_button: bool,
    /// 输入卡下方外置双微胶囊的固定 5 个槽位（左 1、左 2、右 1、右 2、右 3）。
    pub footer_slots: [FooterItem; FOOTER_SLOTS],
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            enabled: true,
            start: true,
            width: ChatWidth::default(),
            custom_width: DEFAULT_CUSTOM_WIDTH,
            density: ProcessDensity::default(),
            focus_hide_stats: false,
            auto_hide_done_tasks: false,
            pet: true,
            queue: true,
            compact_mode_badge: false,
            quick_template_button: false,
            footer_slots: DEFAULT_FOOTER_SLOTS,
        }
    }
}

/// 兼容旧版 `thinking: bool` 读写与缺省字段补全的序列化桥接层。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
struct ConversationWire {
    enabled: bool,
    start: bool,
    width: ChatWidth,
    custom_width: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    density: Option<ProcessDensity>,
    thinking: bool,
    focus_hide_stats: bool,
    auto_hide_done_tasks: bool,
    pet: bool,
    queue: bool,
    compact_mode_badge: bool,
    quick_template_button: bool,
    #[serde(deserialize_with = "read_footer_slots")]
    footer_slots: [FooterItem; FOOTER_SLOTS],
}

impl Default for ConversationWire {
    fn default() -> Self {
        Self {
            enabled: true,
            start: true,
            width: ChatWidth::default(),
            custom_width: DEFAULT_CUSTOM_WIDTH,
            density: None,
            thinking: true,
            focus_hide_stats: false,
            auto_hide_done_tasks: false,
            pet: true,
            queue: true,
            compact_mode_badge: false,
            quick_template_button: false,
            footer_slots: DEFAULT_FOOTER_SLOTS,
        }
    }
}

impl From<ConversationWire> for Conversation {
    fn from(w: ConversationWire) -> Self {
        let density = w.density.unwrap_or(if w.thinking {
            ProcessDensity::Standard
        } else {
            ProcessDensity::Concise
        });
        Self {
            enabled: w.enabled,
            start: w.start,
            width: w.width,
            custom_width: w.custom_width.clamp(MIN_CUSTOM_WIDTH, MAX_CUSTOM_WIDTH),
            density,
            focus_hide_stats: w.focus_hide_stats,
            auto_hide_done_tasks: w.auto_hide_done_tasks,
            pet: w.pet,
            queue: w.queue,
            compact_mode_badge: w.compact_mode_badge,
            quick_template_button: w.quick_template_button,
            footer_slots: w.footer_slots,
        }
    }
}

impl From<Conversation> for ConversationWire {
    fn from(v: Conversation) -> Self {
        Self {
            enabled: v.enabled,
            start: v.start,
            width: v.width,
            custom_width: v.custom_width.clamp(MIN_CUSTOM_WIDTH, MAX_CUSTOM_WIDTH),
            density: Some(v.density),
            thinking: v.density.shows_thinking(),
            focus_hide_stats: v.focus_hide_stats,
            auto_hide_done_tasks: v.auto_hide_done_tasks,
            pet: v.pet,
            queue: v.queue,
            compact_mode_badge: v.compact_mode_badge,
            quick_template_button: v.quick_template_button,
            footer_slots: v.footer_slots,
        }
    }
}

impl Conversation {
    /// 新开的终端先显示对话。
    pub(crate) fn starts(self) -> bool {
        self.enabled && self.start
    }

    pub(crate) fn has_footer(self) -> bool {
        self.footer_slots
            .iter()
            .any(|&item| item != FooterItem::Hidden)
    }

    pub(crate) fn footer_needs_report(self) -> bool {
        self.footer_slots.iter().any(|item| item.needs_report())
    }

    pub(crate) fn footer_needs_composition(self) -> bool {
        self.footer_slots
            .iter()
            .any(|item| item.needs_composition())
    }

    pub(crate) fn footer_needs_daily(self) -> bool {
        self.footer_slots.iter().any(|item| item.needs_daily())
    }

    pub(crate) fn footer_needs_git(self) -> bool {
        self.footer_slots.iter().any(|item| item.needs_git())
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
        let density = if read("showThinking") {
            ProcessDensity::Standard
        } else {
            ProcessDensity::Concise
        };
        Some(Self {
            enabled: old.enabled,
            start: read("startInChat"),
            density,
            pet: read("showPet"),
            queue: read("queueWhileBusy"),
            ..Default::default()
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

#[test]
fn width_density_and_legacy_thinking_round_trip_cleanly() -> anyhow::Result<()> {
    use super::Appearance;
    // 旧版仅记录 thinking: false 时无损升级为 Concise。
    let legacy: Appearance = serde_json::from_str(r#"{"conversation":{"thinking":false}}"#)?;
    assert_eq!(legacy.conversation().density, ProcessDensity::Concise);
    assert!(!legacy.conversation().density.shows_thinking());
    assert_eq!(legacy.conversation().width, ChatWidth::Standard);
    assert!(!legacy.conversation().focus_hide_stats);
    assert!(!legacy.conversation().auto_hide_done_tasks);

    let legacy_on: Appearance = serde_json::from_str(r#"{"conversation":{"thinking":true}}"#)?;
    assert_eq!(legacy_on.conversation().density, ProcessDensity::Standard);

    // 写回同步保留 thinking 兼容字段，并完整往返新字段。
    let mut edited: Appearance = serde_json::from_str("{}")?;
    {
        let conv = edited.conversation_mut();
        conv.width = ChatWidth::Narrow;
        conv.density = ProcessDensity::Detailed;
        conv.focus_hide_stats = true;
        conv.auto_hide_done_tasks = true;
    }
    let json = serde_json::to_value(&edited)?;
    assert_eq!(json["conversation"]["thinking"], serde_json::json!(true));
    assert_eq!(json["conversation"]["density"], serde_json::json!("detailed"));
    assert_eq!(json["conversation"]["width"], serde_json::json!("narrow"));

    let restored: Appearance = serde_json::from_value(json)?;
    assert_eq!(restored.conversation(), edited.conversation());

    edited.conversation_mut().density = ProcessDensity::Concise;
    let concise_json = serde_json::to_value(&edited)?;
    assert_eq!(
        concise_json["conversation"]["thinking"],
        serde_json::json!(false)
    );

    let custom: Appearance =
        serde_json::from_str(r#"{"conversation":{"width":"custom","custom_width":9999}}"#)?;
    assert_eq!(custom.conversation().width, ChatWidth::Custom);
    assert_eq!(custom.conversation().custom_width, MAX_CUSTOM_WIDTH);
    let too_narrow: Appearance =
        serde_json::from_str(r#"{"conversation":{"width":"custom","custom_width":100}}"#)?;
    assert_eq!(too_narrow.conversation().custom_width, MIN_CUSTOM_WIDTH);
    Ok(())
}

#[test]
fn footer_slots_and_composer_toggles_round_trip_and_tolerate_unknown_items() -> anyhow::Result<()> {
    use super::Appearance;
    // 旧配置不含 footer_slots 时自动采用推荐默认组合。
    let legacy: Appearance = serde_json::from_str(r#"{"conversation":{"pet":false}}"#)?;
    assert_eq!(legacy.conversation().footer_slots, DEFAULT_FOOTER_SLOTS);
    assert!(!legacy.conversation().compact_mode_badge);
    assert!(!legacy.conversation().quick_template_button);

    // 未知枚举或数组偏短时安全降级，不破坏整体配置。
    let resilient: Appearance = serde_json::from_str(
        r#"{"conversation":{"footer_slots":["git_branch","future_unknown_metric","output_speed"]}}"#,
    )?;
    assert_eq!(
        resilient.conversation().footer_slots,
        [
            FooterItem::GitBranch,
            FooterItem::Hidden,
            FooterItem::OutputSpeed,
            DEFAULT_FOOTER_SLOTS[3],
            DEFAULT_FOOTER_SLOTS[4],
        ]
    );

    // 修改后完整往返。
    let mut edited: Appearance = serde_json::from_str("{}")?;
    {
        let conv = edited.conversation_mut();
        conv.compact_mode_badge = true;
        conv.quick_template_button = true;
        conv.footer_slots = [
            FooterItem::ProjectDir,
            FooterItem::Environment,
            FooterItem::TurnDuration,
            FooterItem::SessionCost,
            FooterItem::Hidden,
        ];
    }
    let json = serde_json::to_value(&edited)?;
    let restored: Appearance = serde_json::from_value(json)?;
    assert_eq!(restored.conversation(), edited.conversation());
    Ok(())
}

#[test]
fn every_footer_item_icon_exists_in_artwork() {
    use gpui::AssetSource;
    for &item in std::iter::once(&FooterItem::Hidden).chain(FooterItem::ALL.iter()) {
        assert!(
            crate::artwork::Artwork
                .load(item.icon())
                .unwrap()
                .is_some(),
            "missing icon for {item:?}: {}",
            item.icon()
        );
    }
}

fn choice_card(id: (&'static str, usize), title: &str, on: bool, p: Theme) -> Stateful<Div> {
    col()
        .id(id)
        .flex_1()
        .min_w_0()
        .gap(px(6.))
        .border_1()
        .rounded_lg()
        .p(px(12.))
        .bg(rgb(if on { p.hover } else { p.nav }))
        .border_color(rgb(if on { p.accent } else { p.line }))
        .cursor_pointer()
        .hover(move |s| s.border_color(rgb(p.accent)))
        .child(
            row()
                .gap(px(6.))
                .child(
                    text(title.to_owned(), 13., p.text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1()
                        .min_w_0(),
                )
                .when(on, |el| {
                    el.child(
                        row()
                            .justify_center()
                            .rounded_full()
                            .size(px(16.))
                            .bg(rgb(p.primary))
                            .child(icon(CHECK, 11., p.on_primary)),
                    )
                }),
        )
}

fn stacked_block(title: &str, description: &str, p: Theme, content: Div) -> Div {
    col()
        .min_w_0()
        .py(px(12.))
        .gap(px(10.))
        .child(
            col()
                .gap(px(4.))
                .child(text(title.to_owned(), 13., p.text).font_weight(FontWeight::MEDIUM))
                .child(
                    text(description.to_owned(), 12., p.muted).line_height(gpui::rems(18. / 16.)),
                ),
        )
        .child(content)
}

fn option_grid(cols: usize, cards: Vec<Stateful<Div>>) -> Div {
    let count = cards.len();
    let mut iter = cards.into_iter();
    col().gap(px(8.)).children((0..count).step_by(cols).map(|_| {
        let mut line = row().items_stretch().gap(px(9.));
        for _ in 0..cols {
            if let Some(card) = iter.next() {
                line = line.child(card);
            }
        }
        line
    }))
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

    pub(super) fn conversation_settings(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let conv = self.prefs.appearance.conversation();
        let width_cols = if width < 520. {
            1
        } else if width < 900. {
            2
        } else {
            4
        };
        let density_cols = if width < 560. { 1 } else { 3 };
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
        if !conv.enabled {
            return page.child(group(self.t("基本", "General"), p, general));
        }

        let custom_share = ((f32::from(conv.custom_width) - f32::from(MIN_CUSTOM_WIDTH))
            / (1800. - f32::from(MIN_CUSTOM_WIDTH)))
        .clamp(0., 1.)
            * 0.68
            + 0.28;
        let custom_desc = if self.lang() == crate::model::Language::Chinese {
            format!("当前 {}px · 拖动对话栏左缘竖线调节", conv.custom_width)
        } else {
            format!(
                "{}px · drag the left edge handle in chat",
                conv.custom_width
            )
        };
        let width_cards: Vec<_> = [
            (
                ChatWidth::Narrow,
                self.t("窄 · 专注", "Narrow · Focus"),
                self.t(
                    "最大 980px · 收拢行宽，适合长文阅读",
                    "Up to 980px · tighter line length for reading",
                )
                .to_owned(),
                0.44,
            ),
            (
                ChatWidth::Standard,
                self.t("标准 · 适中", "Standard"),
                self.t(
                    "最大 1560px · 兼顾正文与代码块展示",
                    "Up to 1560px · balanced prose and code blocks",
                )
                .to_owned(),
                0.72,
            ),
            (
                ChatWidth::Wide,
                self.t("宽 · 铺满", "Wide · Full"),
                self.t(
                    "铺满左右 · 充分利用整个对话窗格",
                    "Full pane width · fills the available space",
                )
                .to_owned(),
                1.0,
            ),
            (
                ChatWidth::Custom,
                self.t("自定义", "Custom"),
                custom_desc,
                custom_share,
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (variant, title, desc, share))| {
            let on = conv.width == variant;
            let bar_ink = if on {
                mix(p.bg, p.accent, 65)
            } else {
                mix(p.bg, p.muted, 45)
            };
            let bar = |ratio: f32| {
                div()
                    .h(px(3.5))
                    .w(relative((share * ratio).min(1.0)))
                    .rounded_full()
                    .bg(rgb(bar_ink))
            };
            let preview = col()
                .w_full()
                .h(px(36.))
                .rounded(px(6.))
                .bg(rgb(p.bg))
                .border_1()
                .border_color(rgb(p.line))
                .items_center()
                .justify_center()
                .gap(px(4.))
                .px(px(10.))
                .child(bar(1.0))
                .child(bar(0.84))
                .child(bar(0.64));
            choice_card(("conv-width", index), title, on, p)
                .child(preview)
                .child(text(desc, 11.5, p.muted).line_height(gpui::rems(17. / 16.)))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if !ui.provider_writable(cx) {
                        return;
                    }
                    ui.prefs.appearance.conversation_mut().width = variant;
                    ui.remeasure_chats();
                    ui.save();
                    cx.notify();
                }))
        })
        .collect();

        let density_cards: Vec<_> = [
            (
                ProcessDensity::Concise,
                self.t("精简", "Concise"),
                self.t(
                    "隐藏思考过程与常规工具明细，仅保留最终答复、关键变更与失败提示。",
                    "Hides thinking and routine steps; keeps final replies, key changes and failures.",
                ),
            ),
            (
                ProcessDensity::Standard,
                self.t("标准", "Standard"),
                self.t(
                    "默认折叠思考与已完成轮次，合并同类工具步骤，保持清晰节奏。",
                    "Collapses thinking and finished turns, and groups adjacent steps cleanly.",
                ),
            ),
            (
                ProcessDensity::Detailed,
                self.t("详细", "Detailed"),
                self.t(
                    "默认展开思考过程、工具步骤组与历史轮次，展示更多输出与 Diff 预览。",
                    "Expands thinking, tool groups and turn details with longer output and diff previews.",
                ),
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (variant, title, desc))| {
            let on = conv.density == variant;
            choice_card(("conv-density", index), title, on, p)
                .child(text(desc, 11.5, p.muted).line_height(gpui::rems(17. / 16.)))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if !ui.provider_writable(cx) {
                        return;
                    }
                    ui.prefs.appearance.conversation_mut().density = variant;
                    ui.remeasure_chats();
                    ui.save();
                    cx.notify();
                }))
        })
        .collect();

        let focus_hide = setting(
            self.t(
                "进入对话时自动收起右侧统计栏",
                "Auto-hide stats panel in conversation",
            ),
            self.t(
                "停留在实时统计面板且聚焦对话时临时收起右栏，不影响终端视图或文件/Git 面板。",
                "Temporarily collapses the right live-stats panel while focused on a conversation without affecting terminals or Files/Git.",
            ),
            p,
        )
        .child(self.preference_switch(
            "conversation-focus-hide-stats",
            conv.focus_hide_stats,
            p,
            move |ui, _| {
                ui.prefs.appearance.conversation_mut().focus_hide_stats = !conv.focus_hide_stats;
                ui.preferences.chat_stats_override = None;
            },
            cx,
        ));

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
        .child(self.conversation_footer_group(conv, width, p, cx))
        .child(group(
            self.t("布局与宽度", "Layout & width"),
            p,
            col()
                .child(stacked_block(
                    self.t("对话栏宽度", "Conversation width"),
                    self.t(
                        "调节居中对话栏的最大阅读宽度；在对话左缘拖动渐变竖线可直接切换为自定义宽度。",
                        "Sets the maximum width of the conversation column; drag the gradient handle on its left edge to customize.",
                    ),
                    p,
                    option_grid(width_cols, width_cards),
                ))
                .child(separator(p))
                .child(focus_hide),
        ))
        .child(group(
            self.t("过程与信息密度", "Process density"),
            p,
            stacked_block(
                self.t("工具与思考展示密度", "Tool & thinking detail level"),
                self.t(
                    "控制思考过程、工具步骤折叠策略、命令输出与成果卡的默认详略程度。",
                    "Controls default visibility and detail level for thinking, tool step groups, outputs and turn outcomes.",
                ),
                p,
                option_grid(density_cols, density_cards),
            ),
        ))
        .child(group(
            self.t("显示与交互", "Display & interaction"),
            p,
            col()
                .child(self.conversation_switch(
                    "conversation-auto-hide-tasks",
                    (
                        self.t(
                            "任务全部完成后自动收起任务栏",
                            "Auto-hide task bar when all done",
                        ),
                        self.t(
                            "当本轮任务全部完成且已空闲时隐藏输入框上方的任务进度条。",
                            "Hides the task progress bar above the input box once every task finishes and the turn is idle.",
                        ),
                    ),
                    |v| &mut v.auto_hide_done_tasks,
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
                .child(self.conversation_switch(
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
}
