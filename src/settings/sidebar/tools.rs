//! 工具调用卡片：按内置工具、MCP 服务器和 Skill 分组，组内按次数排列。
use super::{live::magenta, *};
use crate::session_history::DailyReport;
use std::collections::BTreeMap;

/// 名称、次数与悬停提示。
type Entry = (String, u64, String);

// 次数相同按名称排列，刷新时行序不跳动。
fn ranked(counts: &BTreeMap<String, u64>) -> Vec<(&String, u64)> {
    let mut rows: Vec<_> = counts.iter().map(|(name, n)| (name, *n)).collect();
    rows.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    rows
}

fn plain(counts: &BTreeMap<String, u64>) -> Vec<Entry> {
    ranked(counts)
        .into_iter()
        .map(|(name, n)| (name.clone(), n, name.clone()))
        .collect()
}

// MCP 一行一个服务器，各工具的次数放在悬停提示中。
fn servers(mcp: &BTreeMap<String, BTreeMap<String, u64>>) -> Vec<Entry> {
    let totals = mcp
        .iter()
        .map(|(server, tools)| (server.clone(), tools.values().sum()))
        .collect();
    ranked(&totals)
        .into_iter()
        .map(|(server, n)| {
            let tools = ranked(&mcp[server])
                .into_iter()
                .map(|(tool, n)| format!("{tool} · {n}"));
            let tip = std::iter::once(server.clone())
                .chain(tools)
                .collect::<Vec<_>>()
                .join("\n");
            (server.clone(), n, tip)
        })
        .collect()
}

impl Workspace {
    pub(super) fn tools_card(&self, body: Div, report: Option<&DailyReport>, p: Theme) -> Div {
        let Some(tools) = report.map(|r| &r.tools).filter(|tools| !tools.is_empty()) else {
            return body.child(text(self.t("暂无工具调用", "No tool calls"), 11., p.muted));
        };
        let groups = [
            (
                self.t("内置工具", "Built-in tools"),
                p.green,
                plain(&tools.builtin),
            ),
            ("MCP", p.blue, servers(&tools.mcp)),
            (
                self.t("Skill / 命令", "Skill / Command"),
                magenta(p),
                plain(&tools.skills),
            ),
        ];
        body.children(
            groups
                .into_iter()
                .enumerate()
                .filter(|(_, (_, _, rows))| !rows.is_empty())
                .map(|(group, (label, color, rows))| {
                    col()
                        .child(
                            row()
                                .h(px(18.))
                                .gap(px(5.))
                                .child(dot(color).size(px(6.)))
                                .child(text(label, 10., color).font_weight(FontWeight::SEMIBOLD)),
                        )
                        .children(rows.into_iter().enumerate().map(|(i, (name, n, tip))| {
                            row()
                                .id(("tool-call", group << 16 | i))
                                .h(px(20.))
                                .min_w_0()
                                .gap(px(8.))
                                // 与组名文字左对齐：6px 圆点加 5px 间距。
                                .pl(px(11.))
                                .child(text(name, 11., p.text).min_w_0().flex_1().truncate())
                                .child(
                                    text(n.to_string(), 11., color)
                                        .flex_none()
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                                .tooltip(p.tip(tip))
                        }))
                }),
        )
    }
}

#[test]
fn mcp_rows_total_each_server_and_list_its_tools_in_the_tip() {
    let count = |rows: &[(&str, u64)]| {
        rows.iter()
            .map(|(name, n)| (name.to_string(), *n))
            .collect::<BTreeMap<_, _>>()
    };
    let mcp = BTreeMap::from([
        ("dbx".to_string(), count(&[("dbx_query", 2)])),
        ("gitnexus".into(), count(&[("impact", 2), ("query", 1)])),
        ("memory".into(), count(&[("read_graph", 2)])),
    ]);
    let rows = servers(&mcp);
    assert_eq!(
        rows.iter().map(|r| (r.0.as_str(), r.1)).collect::<Vec<_>>(),
        [("gitnexus", 3), ("dbx", 2), ("memory", 2)]
    );
    assert_eq!(rows[0].2, "gitnexus\nimpact · 2\nquery · 1");
}
