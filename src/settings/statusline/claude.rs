//! Claude passes a structured JSON event to this program via stdin. No shell snippets
//! are taken from the workspace or the event; only the closed list below can render.
use super::{Appearance, Field};
use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{Read, Seek, Write};
use tempfile::NamedTempFile;

#[rustfmt::skip]
pub(super) const WIDGETS:&[Field]=&[
    ("model","模型","Model","Opus",6),
    ("context-percentage","上下文占比","Context used","35%",8),
    ("current-working-dir","当前目录","Working directory","D:/work/CLI-Manager",11),
    ("git-changes","代码增删","Lines changed","+14 -3",3),
    ("tokens-input","输入 Token","Input tokens","1,250 in",10),
    ("tokens-output","输出 Token","Output tokens","810 out",13),
    ("cache-read","缓存读取","Cache read","12K cache",6),
    ("cache-write","缓存写入","Cache write","234 write",14),
    ("context-window-size","上下文窗口","Context window","200K max",5),
    ("session-cost","会话费用","Session cost","$1.420",10),
    ("session-duration","会话时长","Session duration","4m 26s",12),
    ("usage-5h","5 小时用量","5h usage","5h 32%",14),
    ("usage-7d","周用量","7d usage","7d 57%",6),
    ("version","Claude 版本","Claude version","v2.1",8),
    ("output-style","输出风格","Output style","default",11),
    ("vim-mode","Vim 模式","Vim mode","INSERT",4),
    ("agent","代理名称","Agent","reviewer",13),
    ("workspace-project","项目名称","Project name","CLI-Manager",11),
    ("context-remaining","剩余上下文","Remaining context","65% left",10),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ClaudeStatus {
    pub(crate) enabled: bool,
    pub(super) lines: [Vec<usize>; 3],
    pub(super) inks: [usize; WIDGETS.len()],
    pub(super) powerline: bool,
    pub(super) bold: bool,
}
impl Default for ClaudeStatus {
    fn default() -> Self {
        Self {
            enabled: false,
            lines: [vec![0, 1, 17, 3], vec![], vec![]],
            inks: std::array::from_fn(|i| WIDGETS[i].4),
            powerline: false,
            bold: false,
        }
    }
}
impl ClaudeStatus {
    pub(crate) fn counts(&self) -> (usize, usize) {
        (
            self.lines.iter().filter(|line| !line.is_empty()).count(),
            self.lines.iter().map(Vec::len).sum(),
        )
    }
    pub(crate) fn valid(&self) -> bool {
        self.inks.iter().all(|&i| i < 16)
            && self.lines.iter().any(|l| !l.is_empty())
            && self.lines.iter().all(|line| {
                line.len() <= WIDGETS.len()
                    && line
                        .iter()
                        .enumerate()
                        .all(|(n, &i)| i < WIDGETS.len() && !line[..n].contains(&i))
            })
    }
    fn render(&self, event: &Value) -> String {
        let mut out = String::new();
        for line in &self.lines {
            let mut previous = None;
            for &id in line {
                let Some(value) = sample(id, event) else {
                    continue;
                };
                let ink = self.inks[id];
                let code = if ink < 8 { 30 + ink } else { 90 + ink - 8 };
                if let Some(prev) = previous {
                    if self.powerline {
                        out.push_str(&format!("\x1b[{prev};{}m\u{e0b0}\x1b[0m", code + 10));
                    } else {
                        out.push_str(" · ");
                    }
                } else if !out.is_empty() {
                    out.push('\n')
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

impl Appearance {
    pub(crate) fn claude_status_line(&self) -> Option<String> {
        let s = &self.claude_status;
        if !s.enabled {
            return None;
        }
        // The sole command argument is a bounded, shell-independent hexadecimal snapshot.
        use std::fmt::Write;
        let mut code = String::new();
        for byte in serde_json::to_vec(s).ok()? {
            write!(code, "{byte:02x}").ok()?;
        }
        Some(code)
    }
}

fn sample(id: usize, event: &Value) -> Option<String> {
    let number = |path: &str| event.pointer(path)?.as_f64();
    let count = |path: &str| event.pointer(path)?.as_u64();
    let string = |path: &str| event.pointer(path)?.as_str();
    let value = match id {
        0 => string("/model/display_name")
            .or_else(|| string("/model/id"))?
            .to_owned(),
        1 => format!("{:.0}%", number("/context_window/used_percentage")?),
        2 => string("/workspace/current_dir")
            .or_else(|| string("/cwd"))?
            .to_owned(),
        3 => format!(
            "+{} -{}",
            count("/cost/total_lines_added")?,
            count("/cost/total_lines_removed")?
        ),
        4 => format!(
            "{} in",
            count("/context_window/current_usage/input_tokens")?
        ),
        5 => format!(
            "{} out",
            count("/context_window/current_usage/output_tokens")?
        ),
        6 => format!(
            "{} cache",
            count("/context_window/current_usage/cache_read_input_tokens")?
        ),
        7 => format!(
            "{} write",
            count("/context_window/current_usage/cache_creation_input_tokens")?
        ),
        8 => format!("{} max", count("/context_window/context_window_size")?),
        9 => format!("${:.3}", number("/cost/total_cost_usd")?),
        10 => {
            let t = count("/cost/total_duration_ms")? / 1000;
            format!("{}m {}s", t / 60, t % 60)
        }
        11 => format!(
            "5h {:.0}%",
            number("/rate_limits/five_hour/used_percentage")?
        ),
        12 => format!(
            "7d {:.0}%",
            number("/rate_limits/seven_day/used_percentage")?
        ),
        13 => format!("v{}", string("/version")?),
        14 => string("/output_style/name")?.into(),
        15 => string("/vim/mode")?.into(),
        16 => string("/agent/name")?.into(),
        17 => string("/workspace/project_dir")?
            .trim_end_matches(['\\', '/'])
            .rsplit(['\\', '/'])
            .next()?
            .into(),
        18 => format!(
            "{:.0}% left",
            number("/context_window/remaining_percentage")?
        ),
        _ => return None,
    };
    let clean: String = value
        .chars()
        .filter(|ch| !ch.is_control())
        .take(96)
        .collect();
    (!clean.is_empty()).then_some(clean)
}

fn decode(encoded: &str) -> Option<ClaudeStatus> {
    if encoded.len() > 4096
        || !encoded.as_bytes().iter().all(u8::is_ascii_hexdigit)
        || !encoded.len().is_multiple_of(2)
    {
        return None;
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&encoded[i..i + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    let config: ClaudeStatus = serde_json::from_slice(&bytes).ok()?;
    (config.enabled && config.valid()).then_some(config)
}

pub(crate) fn handle() {
    let Some(layout) = std::env::args_os()
        .nth(2)
        .as_deref()
        .and_then(|a| a.to_str())
        .and_then(decode)
    else {
        return;
    };
    let mut data = Vec::new();
    if std::io::stdin()
        .take(262145)
        .read_to_end(&mut data)
        .is_err()
        || data.len() > 262144
    {
        return;
    }
    if let Ok(event) = serde_json::from_slice(&data) {
        let _ = writeln!(std::io::stdout(), "{}", layout.render(&event));
    }
}

pub(crate) fn prepare(
    encoded: &str,
    args: &[String],
    target: &mut Option<String>,
    snapshot: &mut Option<NamedTempFile>,
    wsl: Option<&crate::wsl::Place>,
) -> Result<()> {
    ensure!(decode(encoded).is_some(), "Invalid Claude layout");
    ensure!(
        (target.is_none() || snapshot.is_some())
            && !args
                .iter()
                .any(|v| v.split('=').next() == Some("--settings")),
        "Claude 状态栏与外部 --settings 冲突，请关闭自定义状态栏 / Disable the custom Claude status line when using external --settings"
    );
    let exe = std::env::current_exe()?;
    let path = exe.to_str().context("Invalid executable path")?;
    ensure!(
        crate::terminal::safe_argument(path) && !path.contains(['$', '`']) && exe.is_absolute(),
        "Unsupported Claude status line executable path"
    );
    // 发行版内的 Claude 经 interop 调用同一个 Windows 程序。
    let program = if let Some(place) = wsl {
        let mapped = place.translate(&exe).context("Invalid executable path")?;
        ensure!(
            !mapped.contains(['"', '$', '`', '\\']),
            "Unsupported Claude status line executable path"
        );
        mapped
    } else {
        path.replace('\\', "/")
    };
    let command = format!("\"{program}\" --claude-statusline {encoded}");
    // Only merge CLI-Manager's own disposable settings file, never a user-supplied path.
    let mut config = if let Some(temp) = snapshot {
        temp.rewind()?;
        serde_json::from_reader::<_, Value>(temp)?
    } else {
        json!({})
    };
    ensure!(
        config.is_object() && config.get("statusLine").is_none(),
        "Claude 状态栏冲突 / Conflicting Claude status line"
    );
    config["statusLine"] = json!({"type":"command","command":command,"padding":0});
    let mut file = tempfile::Builder::new()
        .prefix("cli-manager-")
        .suffix(".json")
        .tempfile()?;
    serde_json::to_writer(&mut file, &config)?;
    file.flush()?;
    let path = file.path().to_str().context("Invalid settings path")?;
    crate::terminal::validate_target(crate::model::Tool::Claude, path)?;
    *target = Some(path.to_owned());
    *snapshot = Some(file);
    Ok(())
}

use super::{Drag, Target, Workspace, agy};
use crate::{settings::terminal::TerminalPalette, style::*, surface::powerline};
use gpui::{Div, FontWeight, prelude::*, px, rgb};

impl Workspace {
    pub(super) fn multiline_preview(&self, target: Target, palette: TerminalPalette) -> Div {
        let (widgets, lines, inks, color, use_powerline, bold) = match target {
            Target::Agy => {
                let cfg = &self.prefs.appearance.agy;
                (
                    agy::WIDGETS,
                    &cfg.lines,
                    &cfg.inks[..],
                    cfg.color,
                    cfg.color && cfg.powerline,
                    cfg.color && cfg.bold,
                )
            }
            _ => {
                let cfg = &self.prefs.appearance.claude_status;
                (
                    WIDGETS,
                    &cfg.lines,
                    &cfg.inks[..],
                    true,
                    cfg.powerline,
                    cfg.bold,
                )
            }
        };
        col()
            .gap(px(3.))
            .children(lines.iter().filter(|line| !line.is_empty()).map(|line| {
                row()
                    .flex_none()
                    .children(line.iter().enumerate().map(|(n, &id)| {
                        let ink = inks[id];
                        let bg = palette.ansi[ink];
                        let fg = if !color {
                            palette.foreground
                        } else if !use_powerline {
                            bg
                        } else if matches!(ink, 0 | 1 | 4 | 5 | 8) {
                            palette.ansi[15]
                        } else {
                            palette.ansi[0]
                        };
                        row()
                            .flex_none()
                            .when(n > 0, |el| {
                                if use_powerline {
                                    let prev = palette.ansi[inks[line[n - 1]]];
                                    el.child(powerline::sample('\u{e0b0}', 13., prev).bg(rgb(bg)))
                                } else {
                                    el.child(text(" · ", 13., palette.ansi[8]))
                                }
                            })
                            .child(
                                text(widgets[id].3, 13., fg)
                                    .when(bold, |el| el.font_weight(FontWeight::BOLD))
                                    .when(use_powerline, |el| el.px(px(7.)).bg(rgb(bg))),
                            )
                    }))
            }))
    }
    pub(super) fn ink_button(&self, id: usize, p: Theme, cx: &Context<Self>) -> Div {
        let ink_idx = match self.status_tool() {
            Target::Agy => self.prefs.appearance.agy.inks[id],
            _ => self.prefs.appearance.claude_status.inks[id],
        };
        let ink = self.preview_palette().ansi[ink_idx];
        let active = self.preferences.status_selected == Some(id);
        row().child(
            row()
                .id(("status-ink", id))
                .size(px(24.))
                .rounded_md()
                .justify_center()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover)))
                .when(active, |el| el.bg(rgb(p.active)))
                .child(dot(ink).size(px(13.)).border_1().border_color(rgb(p.line)))
                .tooltip(p.tip(self.t("设置组件颜色", "Set component color")))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.preferences.status_selected = (!active).then_some(id);
                    cx.notify();
                })),
        )
    }
    fn preview_palette(&self) -> TerminalPalette {
        self.preferences
            .status_theme
            .and_then(|i| super::preview_presets().nth(i))
            .map(|(_, p)| p)
            .unwrap_or_else(|| self.prefs.appearance.terminal_palette(self.prefs.light))
    }
    pub(super) fn multiline_rows(&self, p: Theme, cx: &Context<Self>) -> Div {
        let target = self.status_tool();
        let is_agy = target == Target::Agy;
        let (lines_ref, inks, color, use_powerline, bold) = match target {
            Target::Agy => {
                let cfg = &self.prefs.appearance.agy;
                (
                    &cfg.lines,
                    &cfg.inks[..],
                    cfg.color,
                    cfg.powerline,
                    cfg.bold,
                )
            }
            _ => {
                let cfg = &self.prefs.appearance.claude_status;
                (&cfg.lines, &cfg.inks[..], true, cfg.powerline, cfg.bold)
            }
        };
        let selected = self.preferences.status_row;
        let palette = self.preview_palette();
        let lines = p
            .segmented()
            .children(lines_ref.iter().enumerate().map(|(n, line)| {
                p.segment(
                    ("status-row", n),
                    format!("{} {}", self.t("行", "Line"), n + 1),
                    n == selected,
                )
                .child(text(line.len().to_string(), 11., p.muted))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.preferences.status_row = n;
                    ui.preferences.status_selected = None;
                    cx.notify();
                }))
                .drag_over::<Drag>(move |s, d, _, _| {
                    if d.target == target && d.line != n {
                        s.border_color(rgb(p.accent)).bg(rgb(p.active))
                    } else {
                        s
                    }
                })
                .on_drop(cx.listener(move |ui, d: &Drag, _, cx| {
                    if !ui.status_active()
                        || d.target != target
                        || ui.status_tool() != target
                        || d.line == n
                        || !ui.provider_writable(cx)
                    {
                        return;
                    }
                    let lines = match target {
                        Target::Agy => &mut ui.prefs.appearance.agy.lines,
                        Target::Claude => &mut ui.prefs.appearance.claude_status.lines,
                        Target::Codex => return,
                    };
                    if lines[n].contains(&d.id) || !lines[d.line].contains(&d.id) {
                        return;
                    }
                    lines[d.line].retain(|&i| i != d.id);
                    lines[n].push(d.id);
                    ui.preferences.status_row = n;
                    ui.preferences.status_selected = None;
                    ui.save();
                    cx.notify();
                }))
            }));
        col()
            .gap(px(8.))
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(lines)
                    .child(col().flex_1())
                    .when(is_agy, |el| {
                        el.child(text(self.t("彩色", "Color"), 12., p.sub)).child(
                            self.preference_switch(
                                "agy-color",
                                color,
                                p,
                                |ui, _| {
                                    let next = !ui.prefs.appearance.agy.color;
                                    ui.prefs.appearance.agy.color = next;
                                    if !next {
                                        ui.preferences.status_selected = None;
                                    }
                                },
                                cx,
                            ),
                        )
                    })
                    .when(color, |el| {
                        el.child(text("Powerline", 12., p.sub))
                            .child(self.preference_switch(
                                "status-power",
                                use_powerline,
                                p,
                                move |ui, _| match target {
                                    Target::Agy => {
                                        let c = &mut ui.prefs.appearance.agy;
                                        c.powerline = !c.powerline;
                                    }
                                    Target::Claude => {
                                        let c = &mut ui.prefs.appearance.claude_status;
                                        c.powerline = !c.powerline;
                                    }
                                    Target::Codex => {}
                                },
                                cx,
                            ))
                            .child(text(self.t("粗体", "Bold"), 12., p.sub))
                            .child(self.preference_switch(
                                "status-bold",
                                bold,
                                p,
                                move |ui, _| match target {
                                    Target::Agy => {
                                        let c = &mut ui.prefs.appearance.agy;
                                        c.bold = !c.bold;
                                    }
                                    Target::Claude => {
                                        let c = &mut ui.prefs.appearance.claude_status;
                                        c.bold = !c.bold;
                                    }
                                    Target::Codex => {}
                                },
                                cx,
                            ))
                    }),
            )
            .when_some(
                color.then_some(self.preferences.status_selected).flatten(),
                |el, id| {
                    el.child(
                        row()
                            .flex_wrap()
                            .gap(px(5.))
                            .child(text(self.status_label(id), 12., p.sub))
                            .children(palette.ansi.into_iter().enumerate().map(
                                |(index, rgb_value)| {
                                    row()
                                        .id(("claude-color", index))
                                        .size(px(21.))
                                        .rounded_md()
                                        .justify_center()
                                        .cursor_pointer()
                                        .bg(rgb(rgb_value))
                                        .border_1()
                                        .border_color(rgb(if inks[id] == index {
                                            p.text
                                        } else {
                                            p.line
                                        }))
                                        .hover(move |s| s.border_color(rgb(p.accent)))
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            if ui.provider_writable(cx) {
                                                match target {
                                                    Target::Agy => {
                                                        ui.prefs.appearance.agy.inks[id] = index
                                                    }
                                                    Target::Claude => {
                                                        ui.prefs.appearance.claude_status.inks[id] =
                                                            index
                                                    }
                                                    Target::Codex => {}
                                                }
                                                ui.save();
                                                cx.notify();
                                            }
                                        }))
                                },
                            )),
                    )
                },
            )
            .when(lines_ref[selected].is_empty(), |el| {
                el.child(text(
                    self.t(
                        "从可用组件添加到此行，或将其他行的组件拖到行号上。",
                        "Add components below or drag a component onto a line number.",
                    ),
                    12.,
                    p.muted,
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_rejects_external_settings_and_preserves_managed_config() -> Result<()> {
        let mut a = Appearance::default();
        a.claude_status.enabled = true;
        let code = a.claude_status_line().unwrap();
        assert!(decode("00 &").is_none());
        assert!(
            prepare(
                &code,
                &["--settings=my.json".into()],
                &mut None,
                &mut None,
                None
            )
            .is_err()
        );
        assert!(
            prepare(
                &code,
                &[],
                &mut Some("external.json".into()),
                &mut None,
                None
            )
            .is_err()
        );
        let mut tmp = NamedTempFile::new()?;
        tmp.write_all(br#"{"model":"opus"}"#)?;
        let mut file = Some(tmp);
        let mut path = Some("managed.json".into());
        prepare(&code, &[], &mut path, &mut file, None)?;
        let data: Value = serde_json::from_slice(&std::fs::read(path.as_ref().unwrap())?)?;
        assert_eq!(data["model"], "opus");
        assert!(
            data["statusLine"]["command"]
                .as_str()
                .unwrap()
                .ends_with(&format!(" --claude-statusline {code}"))
        );
        drop(file);
        assert!(!std::path::Path::new(path.as_ref().unwrap()).exists());
        Ok(())
    }
    #[test]
    fn render_omits_missing_values_and_sanitizes_controls() {
        let cfg = ClaudeStatus {
            lines: [vec![0, 1], vec![10], vec![9]],
            ..Default::default()
        };
        let output = cfg
            .render(&json!({"model":{"display_name":"Opus\n\x1b"},"cost":{"total_cost_usd":1.2}}));
        assert_eq!(output, "\x1b[36mOpus\x1b[0m\n\x1b[92m$1.200\x1b[0m");
        assert!(
            !ClaudeStatus {
                lines: [vec![0, 0], vec![], vec![]],
                ..Default::default()
            }
            .valid()
        );
    }
}
