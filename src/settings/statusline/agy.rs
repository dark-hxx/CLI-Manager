//! Antigravity CLI passes a structured JSON event to this program via stdin.
//! Only the closed widget table below can render; no shell snippets come from input.
use super::Field;
use crate::pricing::Pricing;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::io::{Read, Write};

// Persisted IDs: never reorder the original six widgets (0..=5).
const LEGACY_COUNT: usize = 6;

#[rustfmt::skip]
pub(super) const WIDGETS: &[Field] = &[
    ("model", "模型", "Model", "Gemini Neon (Medium)", 6),
    ("current-working-dir", "当前目录", "Working directory", "D:/work/CLI-Manager", 11),
    ("agent-state", "运行状态", "Agent state", "working", 10),
    ("context-percentage", "上下文占比", "Context used", "32%", 14),
    ("tokens-input", "输入 Token", "Input tokens", "88.2K in", 10),
    ("tokens-output", "输出 Token", "Output tokens", "61.1K out", 13),
    ("workspace-project", "项目名称", "Project name", "CLI-Manager", 11),
    ("context-remaining", "剩余上下文", "Remaining context", "68% left", 10),
    ("context-window-size", "上下文窗口", "Context window", "1M max", 5),
    ("cache-read", "缓存读取", "Cache read", "20.9K cache", 6),
    ("cache-write", "缓存写入", "Cache write", "234 write", 14),
    ("session-cost", "会话费用", "Session cost", "$0.421", 10),
    ("vim-mode", "Vim 模式", "Vim mode", "INSERT", 4),
    ("agent", "代理名称", "Agent", "reviewer", 13),
    ("version", "CLI 版本", "CLI version", "v1.4.5", 8),
    ("model-effort", "推理等级", "Reasoning effort", "medium", 14),
    ("quota", "模型额度", "Model quota", "94% quota", 10),
    ("quota-reset", "额度重置", "Quota reset", "reset 5h 12m", 12),
    ("cycle-mode", "循环模式", "Cycle mode", "plan", 13),
    ("subagents", "子代理", "Subagents", "1/2 subagents", 14),
    ("task-count", "后台任务", "Background tasks", "1 task", 12),
    ("artifact-count", "产物数量", "Artifacts", "2 artifacts", 6),
    ("pending-input", "排队消息", "Queued messages", "1 queued", 11),
    ("tool-confirm", "待确认", "Pending confirmation", "confirm", 9),
    ("sandbox", "终端沙箱", "Sandbox", "sandbox", 10),
    ("vcs", "版本控制", "VCS", "git", 3),
    ("conversation-title", "会话标题", "Conversation title", "CLI-Manager", 7),
    ("plan-tier", "订阅套餐", "Plan tier", "Pro", 6),
    ("email", "登录邮箱", "Account email", "dev@example.com", 8),
];

fn default_inks() -> [usize; WIDGETS.len()] {
    std::array::from_fn(|i| WIDGETS[i].4)
}

fn default_lines() -> [Vec<usize>; 3] {
    [vec![0, 1, 2, 3, 4, 5], vec![], vec![]]
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Layout {
    pub(crate) mode: usize,
    pub(super) color: bool,
    pub(super) lines: [Vec<usize>; 3],
    pub(super) inks: [usize; WIDGETS.len()],
    pub(super) powerline: bool,
    pub(super) bold: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            mode: 0,
            color: true,
            lines: default_lines(),
            inks: default_inks(),
            powerline: false,
            bold: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct RawLayout {
    mode: usize,
    #[serde(default = "default_true")]
    color: bool,
    fields: Option<Vec<(usize, bool)>>,
    lines: Option<[Vec<usize>; 3]>,
    inks: Option<Vec<usize>>,
    powerline: bool,
    bold: bool,
}

impl Default for RawLayout {
    fn default() -> Self {
        Self {
            mode: 0,
            color: true,
            fields: None,
            lines: None,
            inks: None,
            powerline: false,
            bold: false,
        }
    }
}

impl<'de> Deserialize<'de> for Layout {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawLayout::deserialize(deserializer)?;
        let lines = if let Some(lines) = raw.lines {
            lines
        } else if let Some(fields) = raw.fields {
            let legacy_ok = fields.len() == LEGACY_COUNT
                && (0..LEGACY_COUNT).all(|id| fields.iter().any(|x| x.0 == id));
            if legacy_ok {
                let active = fields
                    .into_iter()
                    .filter_map(|(id, on)| on.then_some(id))
                    .collect();
                [active, vec![], vec![]]
            } else {
                [vec![], vec![], vec![]]
            }
        } else {
            default_lines()
        };
        let mut inks = default_inks();
        if let Some(saved) = raw.inks {
            if saved.len() > WIDGETS.len() {
                return Err(serde::de::Error::custom("invalid agy statusline inks"));
            }
            for (slot, ink) in inks.iter_mut().zip(saved) {
                *slot = ink;
            }
        }
        Ok(Self {
            mode: raw.mode,
            color: raw.color,
            lines,
            inks,
            powerline: raw.powerline,
            bold: raw.bold,
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Wire {
    #[serde(default = "default_true")]
    color: bool,
    lines: [Vec<usize>; 3],
    inks: Vec<usize>,
    #[serde(default)]
    powerline: bool,
    #[serde(default)]
    bold: bool,
}

impl Layout {
    pub(crate) fn counts(&self) -> (usize, usize) {
        (
            self.lines.iter().filter(|line| !line.is_empty()).count(),
            self.lines.iter().map(Vec::len).sum(),
        )
    }

    pub(crate) fn valid(&self) -> bool {
        self.mode < 3
            && self.inks.iter().all(|&i| i < 16)
            && self.lines.iter().any(|l| !l.is_empty())
            && self.lines.iter().all(|line| {
                line.len() <= WIDGETS.len()
                    && line
                        .iter()
                        .enumerate()
                        .all(|(n, &i)| i < WIDGETS.len() && !line[..n].contains(&i))
            })
    }

    pub(crate) fn encode(&self) -> String {
        let wire = Wire {
            color: self.color,
            lines: self.lines.clone(),
            inks: self.inks.to_vec(),
            powerline: self.powerline,
            bold: self.bold,
        };
        let Ok(bytes) = serde_json::to_vec(&wire) else {
            return String::new();
        };
        use std::fmt::Write as _;
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            let _ = write!(out, "{byte:02x}");
        }
        out
    }

    fn render_event(&self, data: &Value) -> String {
        let mut out = String::new();
        for line in &self.lines {
            let mut previous = None;
            for &id in line {
                let Some(value) = sample(id, data) else {
                    continue;
                };
                if !self.color {
                    if previous.is_some() {
                        out.push_str(" · ");
                    } else if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(&value);
                    previous = Some(0);
                    continue;
                }
                let ink = self.inks[id];
                let code = if ink < 8 { 30 + ink } else { 90 + ink - 8 };
                if let Some(prev) = previous {
                    if self.powerline {
                        out.push_str(&format!("\x1b[{prev};{}m\u{e0b0}\x1b[0m", code + 10));
                    } else {
                        out.push_str(" · ");
                    }
                } else if !out.is_empty() {
                    out.push('\n');
                }
                if self.bold {
                    out.push_str("\x1b[1m");
                }
                if self.powerline {
                    let fg = if matches!(ink, 0 | 1 | 4 | 5 | 8) {
                        97
                    } else {
                        30
                    };
                    out.push_str(&format!("\x1b[{fg};{}m {value} \x1b[0m", code + 10));
                } else {
                    out.push_str(&format!("\x1b[{code}m{value}\x1b[0m"));
                }
                previous = Some(code);
            }
        }
        out
    }
}

fn compact_count(n: u64) -> String {
    if n >= 1_000_000 {
        let whole = n / 1_000_000;
        let rem = (n % 1_000_000) / 100_000;
        if rem == 0 {
            format!("{whole}M")
        } else {
            format!("{whole}.{rem}M")
        }
    } else if n >= 1_000 {
        let whole = n / 1_000;
        let rem = (n % 1_000) / 100;
        if rem == 0 {
            format!("{whole}K")
        } else {
            format!("{whole}.{rem}K")
        }
    } else {
        n.to_string()
    }
}

fn format_duration_secs(secs: u64) -> String {
    if secs >= 86_400 {
        let d = secs / 86_400;
        let h = (secs % 86_400) / 3_600;
        if h == 0 {
            format!("{d}d")
        } else {
            format!("{d}d {h}h")
        }
    } else if secs >= 3_600 {
        let h = secs / 3_600;
        let m = (secs % 3_600) / 60;
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h {m}m")
        }
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

fn quota_metrics(data: &Value) -> (Option<String>, Option<u64>) {
    let Some(buckets) = data.pointer("/quota").and_then(Value::as_object) else {
        return (None, None);
    };
    let mut best_frac: Option<(f64, Option<u64>)> = None;
    let mut best_amount: Option<(f64, Option<u64>)> = None;
    let mut min_reset: Option<u64> = None;
    for bucket in buckets.values() {
        if bucket.get("disabled").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let reset = bucket
            .get("reset_in_seconds")
            .and_then(Value::as_u64)
            .filter(|&s| s > 0);
        if let Some(s) = reset {
            min_reset = Some(min_reset.map_or(s, |cur| cur.min(s)));
        }
        if let Some(frac) = bucket
            .get("remaining_fraction")
            .and_then(Value::as_f64)
            .filter(|v| (0.0..=1.0).contains(v))
            && best_frac.is_none_or(|(cur, _)| frac < cur)
        {
            best_frac = Some((frac, reset));
        }
        if let Some(amt) = bucket
            .get("remaining_amount")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v >= 0.0)
            && best_amount.is_none_or(|(cur, _)| amt < cur)
        {
            best_amount = Some((amt, reset));
        }
    }
    if let Some((frac, reset)) = best_frac {
        return (
            Some(format!("{:.0}% quota", frac * 100.0)),
            reset.or(min_reset),
        );
    }
    if let Some((amt, reset)) = best_amount {
        let shown = if amt.fract() == 0.0 {
            format!("{amt:.0} quota")
        } else {
            format!("{amt:.1} quota")
        };
        return (Some(shown), reset.or(min_reset));
    }
    (None, min_reset)
}

fn sanitize(raw: &str, max_chars: usize) -> Option<String> {
    let clean: String = raw
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .take(max_chars)
        .collect();
    (!clean.trim().is_empty()).then_some(clean)
}

fn sample(id: usize, data: &Value) -> Option<String> {
    let number = |key: &str| data.pointer(key)?.as_f64();
    let count = |key: &str| data.pointer(key)?.as_u64();
    let string = |key: &str| data.pointer(key)?.as_str();
    let raw = match id {
        0 => string("/model/display_name")
            .or_else(|| string("/model/id"))?
            .to_owned(),
        1 => string("/workspace/current_dir")
            .or_else(|| string("/cwd"))?
            .to_owned(),
        2 => string("/agent_state")?.to_owned(),
        3 => {
            let v = number("/context_window/used_percentage")?;
            if !(0.0..=100.).contains(&v) {
                return None;
            }
            format!("{v:.0}%")
        }
        4 => format!(
            "{} in",
            compact_count(count("/context_window/total_input_tokens")?)
        ),
        5 => format!(
            "{} out",
            compact_count(count("/context_window/total_output_tokens")?)
        ),
        6 => string("/workspace/project_dir")
            .or_else(|| string("/workspace/current_dir"))
            .or_else(|| string("/cwd"))?
            .trim_end_matches(['\\', '/'])
            .rsplit(['\\', '/'])
            .next()?
            .to_owned(),
        7 => {
            let v = number("/context_window/remaining_percentage")?;
            if !(0.0..=100.).contains(&v) {
                return None;
            }
            format!("{v:.0}% left")
        }
        8 => {
            let size = count("/context_window/context_window_size")?;
            if size == 0 {
                return None;
            }
            format!("{} max", compact_count(size))
        }
        9 => format!(
            "{} cache",
            compact_count(count(
                "/context_window/current_usage/cache_read_input_tokens"
            )?)
        ),
        10 => format!(
            "{} write",
            compact_count(count(
                "/context_window/current_usage/cache_creation_input_tokens"
            )?)
        ),
        11 => {
            let usd = number("/cost/total_usd")?;
            if !usd.is_finite() || usd < 0.0 || usd > 1e12 {
                return None;
            }
            Pricing::format_usd_e14((usd * 1e14).round() as u128)
        }
        12 => string("/vim/mode")?.to_owned(),
        13 => string("/agent/name")?.to_owned(),
        14 => {
            let ver = string("/version")?;
            if ver.starts_with(['v', 'V']) {
                ver.to_owned()
            } else {
                format!("v{ver}")
            }
        }
        15 => string("/model/effort")?.to_owned(),
        16 => quota_metrics(data).0?,
        17 => format!("reset {}", format_duration_secs(quota_metrics(data).1?)),
        18 => string("/cycle_mode")?.to_owned(),
        19 => {
            let list = data.pointer("/subagents")?.as_array()?;
            if list.is_empty() {
                return None;
            }
            let total = list.len();
            let running = list
                .iter()
                .filter(|item| item.get("status").and_then(Value::as_str) == Some("running"))
                .count();
            if running > 0 && running < total {
                format!("{running}/{total} subagents")
            } else if total == 1 {
                "1 subagent".to_owned()
            } else {
                format!("{total} subagents")
            }
        }
        20 => {
            let n = count("/task_count")?;
            if n == 0 {
                return None;
            }
            if n == 1 {
                "1 task".to_owned()
            } else {
                format!("{n} tasks")
            }
        }
        21 => {
            let n = count("/artifact_count")?;
            if n == 0 {
                return None;
            }
            if n == 1 {
                "1 artifact".to_owned()
            } else {
                format!("{n} artifacts")
            }
        }
        22 => {
            let n = count("/pending_input_count")?;
            if n == 0 {
                return None;
            }
            format!("{n} queued")
        }
        23 => data
            .pointer("/tool_confirmation_pending")?
            .as_bool()?
            .then(|| "confirm".to_owned())?,
        24 => data
            .pointer("/sandbox/enabled")?
            .as_bool()?
            .then(|| "sandbox".to_owned())?,
        25 => string("/vcs/type")?.to_owned(),
        26 => string("/conversation_title")?.to_owned(),
        27 => string("/plan_tier")?.to_owned(),
        28 => string("/email")?.to_owned(),
        _ => return None,
    };
    let limit = if id == 26 { 48 } else { 160 };
    sanitize(&raw, limit)
}

fn legacy_parts<'a>(code: &'a str, data: &'a Value) -> impl Iterator<Item = (usize, String)> + 'a {
    code.bytes().skip(1).filter_map(move |b| {
        let id = b.checked_sub(b'0')? as usize;
        let string = |key: &str| data.pointer(key)?.as_str();
        let raw = match id {
            0 => string("/model/display_name")
                .or_else(|| string("/model/id"))?
                .to_owned(),
            1 => string("/workspace/current_dir")
                .or_else(|| string("/cwd"))?
                .to_owned(),
            2 => string("/agent_state")?.to_owned(),
            3 => {
                let v = data.pointer("/context_window/used_percentage")?.as_f64()?;
                if !(0.0..=100.).contains(&v) {
                    return None;
                }
                format!("{v:.0}%")
            }
            4 => format!(
                "↓ {}",
                data.pointer("/context_window/total_input_tokens")?
                    .as_u64()?
            ),
            5 => format!(
                "↑ {}",
                data.pointer("/context_window/total_output_tokens")?
                    .as_u64()?
            ),
            _ => return None,
        };
        sanitize(&raw, 160).map(|clean| (id, clean))
    })
}

fn decode_hex(encoded: &str) -> Option<Layout> {
    if encoded.len() > 4096
        || encoded.len() < 4
        || !encoded.as_bytes().iter().all(u8::is_ascii_hexdigit)
        || !encoded.len().is_multiple_of(2)
    {
        return None;
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    let wire: Wire = serde_json::from_slice(&bytes).ok()?;
    if wire.inks.len() > WIDGETS.len() {
        return None;
    }
    let mut inks = default_inks();
    for (slot, ink) in inks.iter_mut().zip(wire.inks) {
        *slot = ink;
    }
    let layout = Layout {
        mode: 1,
        color: wire.color,
        lines: wire.lines,
        inks,
        powerline: wire.powerline,
        bold: wire.bold,
    };
    layout.valid().then_some(layout)
}

fn render(code: &str, data: &Value) -> String {
    if let Some(layout) = decode_hex(code) {
        return layout.render_event(data);
    }
    if !(2..=7).contains(&code.len())
        || !matches!(code.as_bytes()[0], b'c' | b'n')
        || code
            .bytes()
            .enumerate()
            .skip(1)
            .any(|(i, b)| !(b'0'..=b'5').contains(&b) || code.as_bytes()[..i].contains(&b))
    {
        return String::new();
    }
    legacy_parts(code, data)
        .map(|(id, s)| {
            if code.starts_with('c') {
                format!("\x1b[{}m{s}\x1b[0m", [36, 34, 32, 33, 35, 35][id])
            } else {
                s
            }
        })
        .collect::<Vec<_>>()
        .join("  ")
}

pub(crate) fn handle() {
    let Some(code) = std::env::args_os().nth(2) else {
        return;
    };
    let mut bytes = vec![];
    if std::io::stdin()
        .take(262145)
        .read_to_end(&mut bytes)
        .is_ok()
        && bytes.len() <= 262144
        && let Ok(event) = serde_json::from_slice(&bytes)
    {
        let _ = writeln!(
            std::io::stdout(),
            "{}",
            render(&code.to_string_lossy(), &event)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn closed_format_omits_invalid_fields() {
        let data = json!({"model":{"id":"test\u{1b}\u{202e}"},"cwd":"here","context_window":{"used_percentage":150,"total_input_tokens":8}});
        assert_eq!(render("n1034", &data), "here  test  ↓ 8");
        for code in ["c00", "x0", "c;", "n7", "7b00"] {
            assert!(render(code, &data).is_empty());
        }
    }

    #[test]
    fn hex_layout_renders_multiline_extended_fields() {
        let mut layout = Layout {
            mode: 2,
            color: false,
            lines: [
                vec![0, 15, 6, 3, 11],
                vec![16, 17, 19, 20, 21, 24, 25],
                vec![12, 18, 22, 23, 27, 14],
            ],
            ..Default::default()
        };
        assert!(layout.valid());
        let code = layout.encode();
        assert!(code.bytes().all(|b| b.is_ascii_hexdigit()));
        let event = json!({
            "model": {"id": "gemini-4-neon-medium", "display_name": "Gemini Neon", "effort": "medium"},
            "workspace": {"current_dir": "/repo/sub", "project_dir": "/repo/CLI-Manager"},
            "context_window": {
                "used_percentage": 14.24,
                "remaining_percentage": 85.76,
                "context_window_size": 1048576,
                "total_input_tokens": 88244,
                "total_output_tokens": 61074,
                "current_usage": {"cache_read_input_tokens": 20857, "cache_creation_input_tokens": 0}
            },
            "cost": {"total_usd": 0.0004},
            "quota": {
                "gemini-weekly": {"remaining_fraction": 0.9378, "reset_in_seconds": 18720},
                "disabled-bucket": {"remaining_fraction": 0.1, "disabled": true}
            },
            "subagents": [{"name": "a", "status": "running"}, {"name": "b", "status": "completed"}],
            "task_count": 1,
            "artifact_count": 2,
            "sandbox": {"enabled": true},
            "vcs": {"type": "git"},
            "vim": {"mode": "INSERT"},
            "cycle_mode": "plan",
            "pending_input_count": 2,
            "tool_confirmation_pending": true,
            "plan_tier": "Pro",
            "version": "1.4.5"
        });
        assert_eq!(
            render(&code, &event),
            "Gemini Neon · medium · CLI-Manager · 14% · <$0.001\n94% quota · reset 5h 12m · 1/2 subagents · 1 task · 2 artifacts · sandbox · git\nINSERT · plan · 2 queued · confirm · Pro · v1.4.5"
        );

        layout.color = true;
        layout.powerline = true;
        layout.bold = true;
        let colored = render(&layout.encode(), &event);
        assert!(colored.contains("\x1b[1m") && colored.contains('\u{e0b0}'));
    }

    #[test]
    fn legacy_json_layout_migrates_without_losing_order() -> anyhow::Result<()> {
        let old = json!({
            "mode": 2,
            "color": false,
            "fields": [[2, true], [0, true], [1, false], [3, true], [4, false], [5, false]]
        });
        let migrated: Layout = serde_json::from_value(old)?;
        assert!(migrated.valid());
        assert_eq!(migrated.mode, 2);
        assert!(!migrated.color);
        assert_eq!(migrated.lines, [vec![2, 0, 3], vec![], vec![]]);
        let roundtrip: Layout = serde_json::from_slice(&serde_json::to_vec(&migrated)?)?;
        assert!(roundtrip.valid());
        assert_eq!(roundtrip.lines, migrated.lines);

        let broken = json!({"mode": 1, "color": true, "fields": [[0, true], [0, true]]});
        assert!(!serde_json::from_value::<Layout>(broken)?.valid());
        Ok(())
    }
}
