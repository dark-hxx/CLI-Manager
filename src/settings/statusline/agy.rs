use super::*;
use serde::Serialize;
use serde_json::{Value, json};
use std::io::{Read, Write};

const ITEMS: [(&str, &str); 6] = [
    ("模型", "Model"),
    ("目录", "Directory"),
    ("状态", "State"),
    ("上下文", "Context"),
    ("输入", "Input"),
    ("输出", "Output"),
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Layout {
    pub(crate) mode: usize,
    color: bool,
    fields: Vec<(usize, bool)>,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            mode: 0,
            color: true,
            fields: (0..6).map(|i| (i, true)).collect(),
        }
    }
}
impl Layout {
    pub(crate) fn valid(&self) -> bool {
        self.mode < 3
            && self.fields.len() == 6
            && self.fields.iter().any(|x| x.1)
            && (0..6).all(|id| self.fields.iter().any(|x| x.0 == id))
    }
    pub(crate) fn encode(&self) -> String {
        let mut s = String::from(if self.color { "c" } else { "n" });
        for &(id, on) in &self.fields {
            if on {
                s.push((b'0' + id as u8) as char);
            }
        }
        s
    }
}
fn parts<'a>(code: &'a str, data: &'a Value) -> impl Iterator<Item = (usize, String)> + 'a {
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
        let clean: String = raw
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .take(160)
            .collect();
        (!clean.trim().is_empty()).then_some((id, clean))
    })
}
fn render(code: &str, data: &Value) -> String {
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
    parts(code, data)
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
impl Workspace {
    pub(super) fn agy_editor(&self, p: Theme, cx: &Context<Self>) -> Div {
        let layout = &self.prefs.appearance.agy;
        let code = layout.encode();
        let sample = json!({"model":{"display_name":"Gemini"},"cwd":"~/FarDock","agent_state":"Working","context_window":{"used_percentage":32,"total_input_tokens":1250,"total_output_tokens":810}});
        let query = self.preferences.status_search.query.trim().to_lowercase();
        let names = [
            self.t("原生", "Native"),
            self.t("自定义", "Custom"),
            self.t("叠加原生", "Stacked"),
        ];
        let last = layout.fields.iter().filter(|v| v.1).count() == 1;
        col()
            .gap(px(14.))
            .flex_none()
            .child(
                row()
                    .gap(px(6.))
                    .children(names.into_iter().enumerate().map(|(i, name)| {
                        p.button(("agy-mode", i), name)
                            .when(i == layout.mode, |s| {
                                s.bg(rgb(p.active)).border_color(rgb(p.primary))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.provider_writable(cx) {
                                    ui.prefs.appearance.agy.mode = i;
                                    ui.save();
                                    cx.notify();
                                }
                            }))
                    }))
                    .child(row().flex_1())
                    .child(text(self.t("彩色", "Color"), 13., p.sub))
                    .child(self.preference_switch(
                        "agy-color",
                        layout.color,
                        p,
                        |ui, _| ui.prefs.appearance.agy.color ^= true,
                        cx,
                    )),
            )
            .child(text(
                self.t(
                    "预览 · 示例数据，确认应用后生效",
                    "Preview · sample data, apply to install",
                ),
                12.,
                p.muted,
            ))
            .child(
                col()
                    .p(px(14.))
                    .rounded_lg()
                    .bg(rgb(0x101318))
                    .gap(px(6.))
                    .when(layout.mode != 1, |e| {
                        e.child(text(
                            self.t(
                                "Antigravity CLI · 原生状态栏",
                                "Antigravity CLI · native status",
                            ),
                            13.,
                            0xe6e6e6,
                        ))
                    })
                    .when(layout.mode != 0, |e| {
                        e.child(
                            row()
                                .flex_wrap()
                                .gap(px(12.))
                                .children(parts(&code, &sample).map(|(i, s)| {
                                    text(
                                        s,
                                        13.,
                                        if layout.color {
                                            [
                                                0x70dcea, 0x88afff, 0x88d092, 0xffd288, 0xdd97ef,
                                                0xdd97ef,
                                            ][i]
                                        } else {
                                            0xe6e6e6
                                        },
                                    )
                                })),
                        )
                    }),
            )
            .child(
                col()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(p.line))
                    .children(
                        layout
                            .fields
                            .iter()
                            .enumerate()
                            .filter(|(_, v)| {
                                let (zh, en) = ITEMS[v.0];
                                zh.contains(&query) || en.to_lowercase().contains(&query)
                            })
                            .map(|(pos, &(id, on))| {
                                let (zh, en) = ITEMS[id];
                                let arrow = |up: bool| {
                                    let to = if up {
                                        pos.checked_sub(1)
                                    } else {
                                        (pos < 5).then_some(pos + 1)
                                    };
                                    p.icon_button(
                                        (if up { "agy-up" } else { "agy-down" }, id),
                                        if up {
                                            "M12 20V4M5 11l7-7 7 7"
                                        } else {
                                            "M12 4v16M5 13l7 7 7-7"
                                        },
                                    )
                                    .when(to.is_none(), |e| e.opacity(0.3))
                                    .when_some(to, |e, to| {
                                        e.on_click(cx.listener(move |ui, _, _, cx| {
                                            if ui.provider_writable(cx) {
                                                ui.prefs.appearance.agy.fields.swap(pos, to);
                                                ui.save();
                                                cx.notify();
                                            }
                                        }))
                                    })
                                };
                                row()
                                    .px(px(12.))
                                    .h(px(46.))
                                    .gap(px(8.))
                                    .when(pos > 0, |e| e.border_t_1().border_color(rgb(p.line)))
                                    .child(text(self.t(zh, en), 13., p.text).flex_1())
                                    .child(arrow(true))
                                    .child(arrow(false))
                                    .child(if last && on {
                                        self.switch_view(("agy-field", id), on, p).opacity(0.55)
                                    } else {
                                        self.preference_switch(
                                            ("agy-field", id),
                                            on,
                                            p,
                                            move |ui, _| {
                                                ui.prefs.appearance.agy.fields[pos].1 ^= true
                                            },
                                            cx,
                                        )
                                    })
                            }),
                    ),
            )
    }
}
#[test]
fn closed_format_omits_invalid_fields() {
    let data = json!({"model":{"id":"test\u{1b}\u{202e}"},"cwd":"here","context_window":{"used_percentage":150,"total_input_tokens":8}});
    assert_eq!(render("n1034", &data), "here  test  ↓ 8");
    for code in ["c00", "x0", "c;", "n7"] {
        assert!(render(code, &data).is_empty());
    }
}
