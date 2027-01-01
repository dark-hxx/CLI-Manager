//! Claude Code。记录是 `projects/<目录>/<会话>.jsonl`，一行一条消息，工具调用与结果是消息里的一段。
use super::{
    Cli, Evidence, Recalled,
    entry::{self, Block, Entry, Role},
    lengthy,
    log::{Log, Progress, Tone, Usage, task_id},
    models::{Model, model_label},
    picture::{self, Picture},
    screen::{self, Asking, Back, Engine, Screen, WriteIn, re},
    step::{self, Diff, Patch, Step, describe},
    text::{clean, millis, plain, readable, string, tagged, tail},
};
use crate::model::Tool;
use regex::Regex;
use serde_json::Value;
use std::{path::Path, sync::LazyLock};

static FOOTER: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)\? for shortcuts|esc to interrupt|shift\+tab to cycle|\bfor agents\b")
});
static INPUT: LazyLock<Regex> = LazyLock::new(|| re(r#"^❯(?:\s+Try "[^"]*"?)?$"#));
/// 例：`▝▜█████▛▘  Opus 5.6 with high effort · Claude Max`，只在启动画面出现。
static ENGINE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^[▀-▟\s]*((?:Opus|Sonnet|Haiku|Fable) \d[\d.]*)(?: \([^)]*\))?(?: with (\w+) effort)?(?: · .*)?$",
    )
});
/// 启动标题里模型那一行，名称可以是第三方的，如 `apikey/gpt-6.3-astra · API Usage Billing`。
static BANNER: LazyLock<Regex> =
    LazyLock::new(|| re(r"^[▀-▟\s]*(\S.*?)(?: \([^)]*\))?(?: with (\w+) effort)?$"));
/// 启动标题里的目录，如 `~/demo`、`D:\work`、`/…/demo`。
static FOLDER: LazyLock<Regex> = LazyLock::new(|| re(r"^[▀-▟\s]*(?:[~/…]|[A-Za-z]:[\\/]|\\\\)"));
/// 例：`◐ medium · /effort`，刚启动或刚换过时写在输入行的右上方。
static LEVEL: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?:^|\s)\S\s+(low|medium|high|xhigh|max|auto|ultracode)\s+·\s+/effort$"));
/// 例：``Set model to `Haiku 5.5` and saved as your default for new sessions``、`Kept model as Opus 5.6`。
static MODEL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^\s*(?:Set model to|Kept model as)\s+`?([^`\n]+?)`?(?:\s+(?:and|for|with)\s.*|\s+\(.*|[.:](?:\s.*)?)?\s*$",
    )
});
/// 例：`Set effort level to high (saved as your default for new sessions): …`。
static EFFORT: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*Set effort level to (\w+)\b"));
static MODE: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^[⏵⏸]+\s*((?:manual mode|accept edits|plan mode|auto mode|bypass permissions) on)\b")
});
/// AskUserQuestion 与审批菜单里的行内手动填写项。
static FREEFORM: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)^(?:type something(?:\s+else)?(?:\.{1,3}|…)?|type here to tell claude\b.*|tell claude what to do (?:differently|instead)\.?|type your (?:own )?answer(?:\.{1,3}|…)?|write-in(?:\.{1,3}|…)?|other(?:\.{1,3}|…)?|自定义输入|手动输入|手动填写|自己填写|输入其他内容)$",
    )
});
/// 独立的手动输入提示行（没有编号选项时）。
static ANSWER_BOX: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)^(?:type here to tell claude\b.*|your answer:?|type your answer(?:\s*\([^)]*\))?\.?)$")
});

pub(super) struct Claude;

impl Cli for Claude {
    fn tool(&self) -> Tool {
        Tool::Claude
    }

    fn name(&self) -> &'static str {
        "Claude"
    }

    fn record(&self, log: &mut Log, session: &str, row: &Value) {
        record(log, session, row);
    }

    fn entry<'a>(&self, row: &'a Value) -> Option<Entry<'a>> {
        let role = match string(&row["type"]) {
            "user" => Role::User,
            "assistant" => Role::Assistant,
            _ => return None,
        };
        let message = &row["message"];
        // 旧记录可以不写角色，但不能与这一行的类型矛盾。
        if !message.is_object() || (!message["role"].is_null() && message["role"] != row["type"]) {
            return None;
        }
        Some(Entry {
            meta: row["isMeta"] == true,
            side: row["isSidechain"].as_bool(),
            ..Entry::new(Some(role), entry::parts(&message["content"]), message)
        })
    }

    fn injected(&self) -> &'static [&'static str] {
        &[
            "<local-command-",
            "<command-name>",
            "<system-reminder>",
            "<tool_result>",
        ]
    }

    fn evidence(&self) -> Evidence {
        Evidence::Registry
    }

    fn screen(&self, lines: &[String], cursor: usize) -> Screen {
        let mut frame = screen::frame(lines, cursor);
        if let Some(menu) = &mut frame.menu {
            for choice in &mut menu.choices {
                if FREEFORM.is_match(choice.label.trim()) {
                    choice.write_in = Some(WriteIn::Inline);
                    choice.checked = None;
                }
            }
            if menu
                .choices
                .get(menu.selected)
                .is_some_and(|choice| choice.write_in == Some(WriteIn::Inline))
            {
                let menu = frame.menu.take().expect("menu checked");
                frame.asking = Some(Asking {
                    context: menu.context,
                    title: menu.title,
                    back: Back::Move(menu.selected > 0),
                });
            }
        } else if !frame.empty(&INPUT, &FOOTER) {
            if !frame
                .shown
                .iter()
                .take(4)
                .any(|s| screen::INPUT_FOOTER.is_match(s) || screen::is_busy(s))
                && frame.shown.iter().take(3).any(|s| screen::HINT.is_match(s))
                && let Some(anchor) = lines.iter().rposition(|line| {
                    let text = screen::unbox(line).1;
                    !screen::OPTION.is_match(text) && ANSWER_BOX.is_match(text)
                })
            {
                let (context, title, has_options) = screen::asking_prompt(lines, anchor);
                frame.asking = Some(Asking {
                    context,
                    title,
                    back: if has_options {
                        Back::Escape
                    } else {
                        Back::Cancel
                    },
                });
            } else {
                frame.confirm = screen::confirm(lines);
            }
        }
        let ready = frame.empty(&INPUT, &FOOTER);
        let mode = frame
            .shown
            .iter()
            .take(6)
            .find_map(|s| Some(MODE.captures(s)?[1].to_owned()));
        Screen {
            // 模型写在启动标题里，不算状态行。
            known: ready || mode.is_some(),
            signed: lines.iter().any(|line| line.contains("Claude Code v")),
            engine: engine(lines, &frame.shown),
            ready,
            mode,
            ..frame.screen()
        }
    }

    fn marks(&self) -> &'static [char] {
        &['❯', '>']
    }

    fn switches_midway(&self) -> bool {
        true
    }

    /// 只在启动画面写明，之后以记录为准。
    fn live(&self) -> bool {
        false
    }

    /// 别名由它自己解析到最新版本。
    fn aliases(&self, chinese: bool) -> Option<Vec<Model>> {
        let model = |id: &str, name: &str, zh: &str, en: &str| Model {
            id: id.into(),
            name: name.into(),
            note: if chinese { zh } else { en }.into(),
            efforts: Vec::new(),
        };
        Some(vec![
            model("opus", "Opus", "适合复杂推理", "For complex reasoning"),
            model("sonnet", "Sonnet", "适合日常编码", "For everyday coding"),
            model("haiku", "Haiku", "快速、省用量", "Fast and light on usage"),
            model(
                "fable",
                "Fable",
                "适合最难、最耗时的任务",
                "For the hardest, longest tasks",
            ),
            model(
                "opusplan",
                "Opus Plan",
                "计划用 Opus，执行用 Sonnet",
                "Opus plans, Sonnet executes",
            ),
            model(
                "default",
                "Default",
                "账号的默认模型",
                "Your account's default",
            ),
        ])
    }

    fn levels(&self) -> &'static [&'static str] {
        &["low", "medium", "high", "xhigh", "max"]
    }

    fn commands(&self) -> &'static [(&'static str, &'static str, &'static str)] {
        &[
            ("/compact", "压缩上下文", "Compact context"),
            ("/clear", "开始新会话", "New session"),
            ("/review", "审查改动", "Review changes"),
            ("/init", "生成 CLAUDE.md", "Create CLAUDE.md"),
        ]
    }

    fn relative(&self, _path: &Path) -> bool {
        true
    }

    fn marks_pastes(&self) -> bool {
        true
    }

    fn quote(&self, path: String) -> String {
        if path.chars().any(char::is_whitespace) {
            format!("@\"{path}\"")
        } else {
            format!("@{path}")
        }
    }

    fn recalled(&self, row: &Value) -> Option<Recalled> {
        let shown = row["display"].as_str()?;
        // 在面板里切换模型与强度时发的命令，不是用户写的话。
        let setting = ["/model ", "/effort "];
        if setting.iter().any(|name| shown.starts_with(name)) {
            return None;
        }
        let (text, pasted) = pasted(shown, &row["pastedContents"])?;
        Some(Recalled {
            place: Some(row["project"].as_str()?.to_owned()),
            text,
            pasted,
        })
    }
}

/// Claude Code 把较长的粘贴另外存放，原处只留 `[Pasted text #1 +2 lines]`。内容找不回来时返回 None。
fn pasted(shown: &str, pastes: &Value) -> Option<(String, Vec<String>)> {
    let mut text = String::new();
    let mut parts = Vec::new();
    let mut rest = shown;
    while let Some(start) = rest.find("[Pasted text #") {
        let mark = &rest[start..];
        let end = mark.find(']')?;
        let id: String = mark["[Pasted text #".len()..end]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let content = pastes[id.as_str()]["content"].as_str()?;
        text.push_str(&rest[..start]);
        rest = &mark[end + 1..];
        // 长的自成一段，翻出来时才认得出哪些是贴上来的。
        let apart = lengthy(content);
        if apart && text.chars().next_back().is_some_and(|c| !c.is_whitespace()) {
            text.push('\n');
        }
        text.push_str(content);
        if apart {
            parts.push(content.to_owned());
            if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
                text.push('\n');
            }
        }
    }
    text.push_str(rest);
    Some((text, parts))
}

/// 去掉较长的粘贴外面那层 `<pasted_content id="0efb">` 标记，内容自成一段。
fn unmarked(text: &str) -> String {
    const OPEN: &str = "<pasted_content id=\"";
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(OPEN) {
        let inner = &rest[start + OPEN.len()..];
        let found = inner.split_once("\">").and_then(|(id, inner)| {
            let plain = !id.is_empty() && id.len() <= 32 && !id.contains(['"', '<', '\n']);
            plain.then(|| inner.split_once(&format!("</pasted_content id=\"{id}\">")))?
        });
        let Some((inner, after)) = found else { break };
        let inner = inner.trim_matches('\n');
        out.push_str(rest[..start].trim_end());
        if !out.is_empty() && !out.ends_with('\n') && !inner.is_empty() {
            out.push('\n');
        }
        out.push_str(inner);
        rest = after.trim_start_matches('\n');
        if !rest.is_empty() {
            out.push('\n');
        }
    }
    out.push_str(rest);
    out
}

fn without_reminders(raw: &str) -> String {
    const OPEN: &str = "<system-reminder>";
    const CLOSE: &str = "</system-reminder>";
    let mut out = String::new();
    let mut rest = raw;
    while let Some(start) = rest.find(OPEN) {
        out.push_str(&rest[..start]);
        rest = rest[start..]
            .find(CLOSE)
            .map_or("", |end| &rest[start + end + CLOSE.len()..]);
    }
    out.push_str(rest);
    out.trim().to_owned()
}

#[derive(Debug, PartialEq)]
enum Typed {
    Prompt(String),
    /// CLI 自己处理的命令：`/model`、`! git status`。
    Local(String),
    Output(String),
    Task(String),
    Interrupted,
    Hidden,
}

/// Claude Code 写进用户行的不一定是用户输入：命令输出、后台通知与注入的说明都在这里分开。
fn typed(raw: &str) -> Typed {
    let head = raw.trim_start();
    if head.starts_with("[Request interrupted by user") {
        return Typed::Interrupted;
    }
    if head.starts_with("<command-name>") || head.starts_with("<command-message>") {
        let Some(name) = tagged(head, "command-name").filter(|s| !s.is_empty()) else {
            return Typed::Hidden;
        };
        let args = tagged(head, "command-args").unwrap_or_default();
        return Typed::Local(format!("{name} {args}").trim_end().to_owned());
    }
    if head.starts_with("<bash-input>")
        && let Some(command) = tagged(head, "bash-input")
    {
        return Typed::Local(format!("! {command}"));
    }
    if head.starts_with("<task-notification>") {
        let parts: Vec<_> = ["summary", "event", "result"]
            .iter()
            .filter_map(|tag| tagged(head, tag))
            .filter(|s| !s.is_empty())
            .collect();
        return Typed::Task(parts.join("\n"));
    }
    let outputs = [
        "local-command-stdout",
        "local-command-stderr",
        "bash-stdout",
        "bash-stderr",
    ];
    if outputs
        .iter()
        .any(|tag| head.starts_with(&format!("<{tag}>")))
    {
        let text: Vec<_> = outputs
            .iter()
            .filter_map(|tag| tagged(head, tag))
            .filter(|s| !s.is_empty())
            .collect();
        return Typed::Output(text.join("\n"));
    }
    if head.starts_with("<local-command-caveat>") {
        return Typed::Hidden;
    }
    let text = unmarked(&without_reminders(raw)).trim().to_owned();
    if text.is_empty() {
        Typed::Hidden
    } else {
        Typed::Prompt(text)
    }
}

/// 编辑记录带 `structuredPatch`，新建文件只有全文。
fn diff(result: &Value) -> Option<Diff> {
    let hunks = result["structuredPatch"].as_array()?;
    let mut patch = Patch::default();
    if hunks.is_empty() && result["type"] == "create" {
        for line in string(&result["content"]).lines() {
            patch.line('+', line);
        }
        return patch.finish();
    }
    for hunk in hunks {
        patch.head(&format!("-{} +{}", hunk["oldStart"], hunk["newStart"]));
        for line in hunk["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .map(string)
            .filter(|line| !line.starts_with('\\'))
        {
            if let Some(mark @ ('+' | '-' | ' ')) = line.chars().next() {
                patch.line(mark, &line[1..]);
            }
        }
    }
    patch.finish()
}

fn record(log: &mut Log, session: &str, row: &Value) {
    if row["isSidechain"] == true {
        return;
    }
    if row["sessionId"].as_str().is_some_and(|id| id != session) {
        log.conflict = true;
        return;
    }
    let at = millis(&row["timestamp"]);
    match string(&row["type"]) {
        "user" if row["isMeta"] != true && row["isCompactSummary"] != true => user(log, at, row),
        "assistant" => reply(log, at, row),
        "system" => system(log, at, row),
        "attachment" => {
            let a = &row["attachment"];
            // 正文里用 `@` 引用的图片，内容写在紧跟着的这一行。
            if a["type"] == "file" && a["content"]["type"] == "image" {
                let paths = [string(&a["filename"]), string(&a["displayPath"])];
                let mut picture = Picture::data(string(&a["content"]["file"]["base64"]));
                let name = paths[0].rsplit(['/', '\\']).next();
                picture.name = picture::title(name.unwrap_or_default());
                log.attach(picture, |text| mention(text, &paths));
                return;
            }
            if a["type"] != "queued_command" {
                return;
            }
            let text = readable(&a["prompt"]);
            let mut pictures = step::pictures(&a["prompt"]);
            number(&mut pictures, &a["imagePasteIds"], &text);
            let human = a["origin"]["kind"].as_str().is_none_or(|k| k == "human");
            match (string(&a["commandMode"]), typed(&text)) {
                ("task-notification", Typed::Task(text)) => log.mark(at, Tone::Task, &text),
                ("prompt", Typed::Prompt(text)) if human => log.prompt(at, &text, pictures, true),
                ("prompt", Typed::Hidden) if human && !pictures.is_empty() => {
                    log.prompt(at, "", pictures, true)
                }
                _ => {}
            }
        }
        _ => {}
    }
}

/// 启动标题写明的模型与强度。版本号下面一行是模型：宽的时候后面接着计费方式，窄的时候计费方式另起一行。
fn engine(lines: &[String], shown: &[&str]) -> Option<Engine> {
    let level = shown.iter().find_map(|line| LEVEL.captures(line));
    let level = level.map(|found| found[1].to_owned());
    let known = screen::engine(lines, &ENGINE).or_else(|| {
        let at = lines.iter().rposition(|s| s.contains("Claude Code v"))?;
        let row = |n: usize| lines.get(at + n).map(|s| s.trim_matches([' ', '│', '┃']));
        let (model, next) = (row(1)?, row(2)?);
        if model.is_empty() || FOLDER.is_match(model) {
            return None;
        }
        let model = match model.rsplit_once(" · ") {
            Some((model, _)) if FOLDER.is_match(next) => model,
            _ => model,
        };
        let found = BANNER.captures(model)?;
        Some(Engine {
            model: model_label(&found[1]),
            effort: found.get(2).map(|m| m.as_str().to_owned()),
        })
    })?;
    Some(Engine {
        effort: level.or(known.effort),
        ..known
    })
}

/// `/model` 与 `/effort` 的结果。选了「No, go back」时写的是仍在用的那个，以它为准。
fn settled(log: &mut Log, at: Option<i64>, text: &str) {
    let text = plain(text);
    if let Some(found) = MODEL.captures(&text) {
        log.model = Some(clean(&found[1], 120));
        log.set.model = at;
    } else if let Some(found) = EFFORT.captures(&text) {
        log.effort = Some(clean(&found[1], 24));
        log.set.effort = at;
    }
}

/// 直接贴进输入框的图片，正文里只有编号。
fn number(pictures: &mut [Picture], ids: &Value, text: &str) {
    for (index, picture) in pictures.iter_mut().enumerate() {
        let id = ids[index].as_u64().unwrap_or(index as u64 + 1);
        picture.mention = picture::numbered(id, text).unwrap_or_default();
    }
}

/// 正文里引用这个文件的那一段，如 `@src/a.png`、`@"C:\图 片\a.png"`。斜杠方向与大小写不必一致。
fn mention(text: &str, paths: &[&str]) -> Option<String> {
    let alike = |a: &str, b: &str| {
        a.len() == b.len()
            && a.bytes().zip(b.bytes()).all(|(a, b)| {
                a.eq_ignore_ascii_case(&b) || matches!((a, b), (b'/' | b'\\', b'/' | b'\\'))
            })
    };
    text.match_indices('@').find_map(|(at, _)| {
        let rest = &text[at + 1..];
        let quote = usize::from(rest.starts_with('"'));
        let rest = &rest[quote..];
        let path = paths.iter().filter(|path| !path.is_empty());
        let mut path = path.filter(|path| rest.get(..path.len()).is_some_and(|s| alike(s, path)));
        let end = path.next()?.len();
        if quote == 1 && !rest[end..].starts_with('"') {
            return None;
        }
        Some(text[at..at + 1 + end + 2 * quote].to_owned())
    })
}

fn user(log: &mut Log, at: Option<i64>, row: &Value) {
    // 新建任务的编号只写在结果里。
    let task = &row["toolUseResult"]["task"];
    if let Some(id) = task_id(&task["id"]) {
        log.task(id, task["subject"].as_str(), task["status"].as_str());
    }
    let mut text = String::new();
    let mut pictures = Vec::new();
    for part in entry::parts(&row["message"]["content"]) {
        match entry::block(part) {
            Some(Block::Text(part)) => {
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(part);
            }
            Some(Block::Image(part)) => pictures.push(Picture::part(part)),
            Some(Block::Result {
                id,
                content,
                failed,
            }) => {
                let diff = diff(&row["toolUseResult"]).filter(|_| !failed);
                let (output, cut) = tail(&readable(content));
                log.returned(at, id, |step| {
                    step.failed = failed;
                    step.pictures = step::pictures(content);
                    if diff.is_some() {
                        step.diff = diff;
                    } else {
                        step.output = output;
                        step.output_cut = cut;
                    }
                });
            }
            _ => {}
        }
    }
    number(&mut pictures, &row["imagePasteIds"], &text);
    match typed(&text) {
        Typed::Prompt(text) => log.prompt(at, &text, pictures, false),
        Typed::Hidden if !pictures.is_empty() => log.prompt(at, "", pictures, false),
        Typed::Local(text) if text.starts_with('!') || row["rowSource"] == "local" => {
            log.local(at, &text)
        }
        // `/init` 这类会交给模型，照旧算一轮。
        Typed::Local(text) => log.prompt(at, &text, pictures, false),
        Typed::Output(text) => {
            log.output(at, &text);
            settled(log, at, &text);
            // 命令已有结果，不会再有回复。没有 rowSource 的记录只能这样认。
            if log.progress == Progress::Sent {
                log.progress = Progress::Idle;
            }
        }
        Typed::Task(text) => log.mark(at, Tone::Task, &text),
        Typed::Interrupted => {
            log.mark(at, Tone::Stopped, "");
            log.progress = Progress::Idle;
        }
        Typed::Hidden => {}
    }
}

fn reply(log: &mut Log, at: Option<i64>, row: &Value) {
    let message = &row["message"];
    if message["model"] == "<synthetic>" {
        let text = readable(&message["content"]);
        if row["isApiErrorMessage"] == true || text.trim_start().starts_with("API Error") {
            log.mark(at, Tone::Error, &text);
        }
        log.progress = Progress::Idle;
        return;
    }
    if let Some(model) = message["model"].as_str() {
        log.model = Some(clean(model, 120));
    }
    let used: u64 = [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
        "output_tokens",
    ]
    .iter()
    .filter_map(|key| message["usage"][*key].as_u64())
    .sum();
    if used > 0 {
        log.usage = Some(Usage { used, window: None });
    }
    if let Some(out) = message["usage"]["output_tokens"].as_u64() {
        log.note_output(at, message["id"].as_str(), out);
    }
    if let Some(effort) = ["effort", "perTurnEffort"]
        .iter()
        .find_map(|k| row[*k].as_str())
    {
        log.effort = Some(clean(effort, 24));
    }
    let last = matches!(
        string(&message["stop_reason"]),
        "end_turn" | "stop_sequence"
    );
    let ms = row["thinkingDurationMs"].as_f64().map(|ms| ms as i64);
    for part in entry::parts(&message["content"]) {
        match entry::block(part) {
            Some(Block::Text(text)) => log.reply(at, text, last),
            Some(Block::Thought(text)) => log.thought(at, string(text), ms),
            Some(Block::Encrypted) => log.thought(at, "", ms),
            Some(Block::Call { id, name, input }) => {
                log.planned(name, input);
                let mut step = Step::new(name);
                describe(&mut step, name, input);
                log.call(at, id, step);
            }
            _ => {}
        }
    }
}

fn system(log: &mut Log, at: Option<i64>, row: &Value) {
    let content = string(&row["content"]);
    match string(&row["subtype"]) {
        "compact_boundary" => {
            let tokens = row["compactMetadata"]["preTokens"].as_u64();
            let text = tokens.map_or(String::new(), |n| format!("{}k tokens", n / 1000));
            log.mark(at, Tone::Compact, &text);
        }
        "api_error" => {
            let error = &row["error"];
            let text = [
                error,
                &error["message"],
                &error["error"]["message"],
                &error["error"]["error"]["message"],
            ]
            .into_iter()
            .find_map(|v| v.as_str().filter(|s| !s.trim().is_empty()))
            .unwrap_or("API Error");
            let count = row["retryAttempt"]
                .as_u64()
                .zip(row["maxRetries"].as_u64())
                .map_or(String::new(), |(n, max)| format!(" · {n}/{max}"));
            log.mark(at, Tone::Retry, &format!("{text}{count}"));
        }
        "informational" | "model_refusal_fallback" => log.mark(at, Tone::Notice, content),
        // 离开一阵后 CLI 写的回顾，末尾带一句如何关闭的说明。
        "away_summary" => {
            let text = content.trim_end();
            let text = text
                .strip_suffix("(disable recaps in /config)")
                .or_else(|| text.strip_suffix("(turn off recaps in /config)"))
                .unwrap_or(text);
            log.mark(at, Tone::Notice, text);
        }
        // 每轮结束都会写；答复没带停止原因时靠它收尾。还有后台任务时这一轮并未结束。
        "turn_duration"
            if ["pendingBackgroundAgentCount", "pendingWorkflowCount"]
                .iter()
                .all(|key| row[*key].as_u64().unwrap_or(0) == 0) =>
        {
            log.settle()
        }
        "model_refusal_no_fallback" => {
            log.mark(at, Tone::Error, content);
            log.progress = Progress::Idle;
        }
        "local_command" => match typed(content) {
            Typed::Local(text) => log.local(at, &text),
            Typed::Output(text) => {
                log.output(at, &text);
                settled(log, at, &text);
            }
            _ => {}
        },
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_text_is_shown_without_its_marks() {
        let prompt = |raw: &str| match typed(raw) {
            Typed::Prompt(text) => text,
            other => panic!("{other:?}"),
        };
        let log = "ERROR 1\nERROR 2\n\nERROR 3";
        let marked =
            format!("\n\n<pasted_content id=\"0efb\">\n{log}\n</pasted_content id=\"0efb\">\n");
        assert_eq!(prompt(&marked), log);
        assert_eq!(
            prompt(&format!("帮我看 {marked}\n然后修好")),
            format!("帮我看\n{log}\n然后修好")
        );
        assert_eq!(prompt(&marked.repeat(2)), format!("{log}\n{log}"));
        // 开头是「!」的日志是内容，不是命令。
        assert_eq!(
            prompt(&marked.replace("ERROR 1", "! x")).lines().next(),
            Some("! x")
        );
        // 不成对的就是用户写的字。
        for text in [
            "<pasted_content id=\"0efb\">",
            "说说 <pasted_content id=\"a\">x</pasted_content id=\"b\">",
        ] {
            assert_eq!(prompt(text), text);
        }
    }
}
