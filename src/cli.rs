//! 对各个 CLI 的适配。会话记录、终端画面、切换命令、输入历史的写法都收在这里，每个 CLI 一个文件；
//! 对话视图、历史正文与子代理面板只用整理后的结构，不自己判断是哪个 CLI、不认原始字段。
//! CLI 改了格式，只改它自己的那个文件；支持新的 CLI，实现 [`Cli`] 并登记到 [`ALL`]。
//!
//! 这里只解析已经读到的内容，不执行命令，不打开记录提到的路径。
mod antigravity;
mod claude;
mod codex;
pub(crate) use codex::parse_models_json;
pub(crate) mod entry;
pub(crate) mod log;
pub(crate) mod models;
pub(crate) mod picture;
pub(crate) mod screen;
pub(crate) mod step;
mod text;

use crate::model::Tool;
use entry::Entry;
use log::Log;
use models::Model;
use screen::Screen;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// 没有 Hook 时，靠什么确认终端里是哪个会话。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Evidence {
    /// 每个进程登记当前会话；登记之前再比对提问。
    Registry,
    /// 记录里的提问与终端上出现过的比对。
    Records,
    /// 提问另外记在一处，与它比对。
    History,
}

/// 输入历史里的一句话。
pub(crate) struct Recalled {
    pub(crate) text: String,
    /// 在哪个目录说的；不分目录时为空。
    pub(crate) place: Option<String>,
    /// 其中哪些是贴上来的。
    pub(crate) pasted: Vec<String>,
}

/// 贴上来的内容长到要与手写的字分开：Claude Code 从这个长度起会单独标出来。
pub(crate) fn lengthy(text: &str) -> bool {
    text.lines().count() > 3 || text.chars().count() > 800
}

pub(crate) trait Cli: Sync {
    fn tool(&self) -> Tool;

    /// 界面上的短名。
    fn name(&self) -> &'static str;

    // —— 会话记录

    /// 把主会话记录里的一行记进对话。`session` 为已核对的会话编号。
    fn record(&self, log: &mut Log, session: &str, row: &Value);

    /// 这一行是谁说的、分成哪几段。不是消息、工具或结果时返回 None。
    fn entry<'a>(&self, _row: &'a Value) -> Option<Entry<'a>> {
        None
    }

    /// 用户行里由 CLI 自己写进去的内容，以这些开头。
    fn injected(&self) -> &'static [&'static str] {
        &[]
    }

    fn evidence(&self) -> Evidence;

    // —— 终端画面

    fn screen(&self, lines: &[String], cursor: usize) -> Screen;

    /// 终端里已发出的提问，行首用这些符号。
    fn marks(&self) -> &'static [char];

    /// 状态行一直写着模型与强度。没有的以会话记录为准。
    fn live(&self) -> bool {
        true
    }

    /// 换到最高几档时用动画盖住状态行。
    fn animates(&self) -> bool {
        false
    }

    /// 进程名是不是它；`name` 为不带 `.exe` 的小写名称。
    fn process(&self, name: &str) -> bool {
        name == self.tool().command()
    }

    // —— 模型与思考强度

    /// 模型与强度在它自己的面板里一起选。
    fn panel(&self) -> bool {
        false
    }

    /// 不必读文件就知道的模型。
    fn aliases(&self, _chinese: bool) -> Option<Vec<Model>> {
        None
    }

    /// 写在本机的模型清单，`home` 是它的配置目录。没有时为空，改用它自己的选择菜单。
    fn models(&self, _home: &Path) -> Vec<Model> {
        Vec::new()
    }

    /// 清单没写明时可选的强度，由弱到强。
    fn levels(&self) -> &'static [&'static str] {
        &["low", "medium", "high", "xhigh"]
    }

    /// 工作途中也收切换模型与强度的命令。
    fn switches_midway(&self) -> bool {
        false
    }

    fn switch_model(&self, id: &str) -> String {
        format!("/model {id}")
    }

    fn switch_effort(&self, level: &str) -> String {
        format!("/effort {level}")
    }

    // —— 输入

    /// 「+」菜单里的常用命令：命令、中文与英文说明。
    fn commands(&self) -> &'static [(&'static str, &'static str, &'static str)];

    /// 能把消息并进正在跑的一轮。
    fn jumps(&self) -> bool {
        true
    }

    /// 项目内的文件写相对路径。
    fn relative(&self, _path: &Path) -> bool {
        false
    }

    /// 引用一个文件的写法。
    fn quote(&self, path: String) -> String;

    /// 一条消息分几次粘贴。
    fn pieces<'a>(&self, text: &'a str) -> Vec<&'a str> {
        vec![text]
    }

    /// 较长的粘贴会被标成「贴上来的内容」，与用户说的话分开看待。手写的字要拆成小段写入，免得混进去。
    fn marks_pastes(&self) -> bool {
        false
    }

    /// 这一次粘贴会成为附件，不留在消息文字里。
    fn attached(&self, _piece: &str) -> bool {
        false
    }

    /// 它自己记下的输入历史在哪里，`root` 是会话目录。
    fn history(&self, root: &Path) -> Vec<PathBuf> {
        // 会话目录的上一级是 CLI 的主目录。
        let home = root.parent();
        home.map(|home| home.join("history.jsonl"))
            .into_iter()
            .collect()
    }

    /// 输入历史里的一行；不该翻出来的返回 None。
    fn recalled(&self, row: &Value) -> Option<Recalled>;
}

pub(crate) const ALL: [&dyn Cli; 3] = [&claude::Claude, &codex::Codex, &antigravity::Antigravity];

/// 支持对话的 CLI 才有适配。
pub(crate) fn adapter(tool: Tool) -> Option<&'static dyn Cli> {
    ALL.into_iter().find(|cli| cli.tool() == tool)
}

/// 看起来是用户说的，其实是 CLI 写进去的说明或命令输出。
pub(crate) fn injected(text: &str) -> bool {
    let text = text.trim_start();
    ALL.iter()
        .flat_map(|cli| cli.injected())
        .any(|prefix| text.starts_with(prefix))
}
