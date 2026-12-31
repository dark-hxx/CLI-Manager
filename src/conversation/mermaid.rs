//! 原生离线 Mermaid 图表解析、GPUI 精确测宽排版与矢量绘制（支持 flowchart/graph、sequenceDiagram、stateDiagram）。
use crate::{settings::mix, style::*};
use gpui::{
    AnyElement, App, Bounds, Context, Div, Element, ElementId, FontWeight, GlobalElementId,
    InspectorElementId, InteractiveElement, IntoElement, KeyDownEvent, LayoutId, ParentElement,
    PathBuilder, Pixels, Point, ShapedLine, SharedString, Size, Stateful,
    StatefulInteractiveElement, Styled, TextAlign, TextRun, Window, div, fill, font, point, px,
    rgb, rgba, size,
};
use std::{collections::HashMap, sync::Arc};

const MAX_BYTES: usize = 64 * 1024;
const MAX_NODES: usize = 128;
const MAX_EDGES: usize = 256;
const MAX_MESSAGES: usize = 256;
const MAX_SUBGRAPHS: usize = 32;
const MAX_SUBGRAPH_DEPTH: usize = 4;

const SCALE_MIN: f32 = 0.5;
const SCALE_MAX: f32 = 2.5;
const SCALE_STEP: f32 = 0.2;

/// 对话区点击「放大」后展示的 Mermaid 灯箱状态。
#[derive(Clone, Debug)]
pub(crate) struct MermaidZoom {
    pub source: String,
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum MermaidError {
    Unsupported(String),
    ParseFailed,
    TooLarge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Direction {
    Td,
    Bt,
    Lr,
    Rl,
}

impl Direction {
    fn from_token(tok: &str) -> Option<Self> {
        match tok.to_ascii_uppercase().as_str() {
            "TD" | "TB" => Some(Self::Td),
            "BT" => Some(Self::Bt),
            "LR" => Some(Self::Lr),
            "RL" => Some(Self::Rl),
            _ => None,
        }
    }

    fn is_horizontal(self) -> bool {
        matches!(self, Self::Lr | Self::Rl)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NodeShape {
    Bare,
    Rect,
    Round,
    Stadium,
    Diamond,
    Hexagon,
    Circle,
    DoubleCircle,
    Subroutine,
    Cylinder,
    Parallelogram,
    Asymmetric,
    StartState,
    EndState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EdgeStyle {
    Solid,
    Dotted,
    Thick,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArrowKind {
    None,
    Forward,
    Both,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FlowNode {
    pub id: String,
    pub label: String,
    pub shape: NodeShape,
    pub fill_color: Option<u32>,
    pub stroke_color: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FlowEdge {
    pub from: usize,
    pub to: usize,
    pub label: String,
    pub style: EdgeStyle,
    pub arrow: ArrowKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FlowSubgraph {
    pub id: String,
    pub title: String,
    pub parent: Option<usize>,
    pub nodes: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct FlowGraph {
    pub direction: Direction,
    pub nodes: Vec<FlowNode>,
    pub edges: Vec<FlowEdge>,
    pub subgraphs: Vec<FlowSubgraph>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeqParticipant {
    pub id: String,
    pub label: String,
    pub is_actor: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SeqArrowKind {
    Filled,
    Open,
    Cross,
    Async,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NotePos {
    LeftOf,
    RightOf,
    Over,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SeqRow {
    Message {
        from: usize,
        to: usize,
        label: String,
        dashed: bool,
        kind: SeqArrowKind,
    },
    Note {
        pos: NotePos,
        left_p: usize,
        right_p: usize,
        text: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeqActivation {
    pub participant: usize,
    pub start_row: usize,
    pub end_row: usize,
    pub level: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeqGroup {
    pub kind: String,
    pub label: String,
    pub start_row: usize,
    pub end_row: usize,
    pub dividers: Vec<(usize, String)>,
    pub depth: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeqGraph {
    pub participants: Vec<SeqParticipant>,
    pub rows: Vec<SeqRow>,
    pub activations: Vec<SeqActivation>,
    pub groups: Vec<SeqGroup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Diagram {
    Flow(FlowGraph),
    State(FlowGraph),
    Sequence(SeqGraph),
}

pub(super) fn is_mermaid_lang(lang: &str) -> bool {
    lang.eq_ignore_ascii_case("mermaid") || lang.eq_ignore_ascii_case("mmd")
}

pub(super) fn diagram_kind_label(diagram: &Diagram) -> &'static str {
    match diagram {
        Diagram::Flow(_) => "flowchart",
        Diagram::Sequence(_) => "sequence",
        Diagram::State(_) => "state",
    }
}

mod parser;
pub(super) use parser::parse;

// ============================================================================
// 布局引擎（Sugiyama 分层 + 虚拟节点穿插消交叉 + 时序线性对齐 + GPUI 实测宽高）
// ============================================================================

#[derive(Clone)]
struct ShapedBlock {
    lines: Vec<ShapedLine>,
    width: f32,
    height: f32,
    line_height: f32,
}

fn shape_multiline(
    text: &str,
    font_size: f32,
    line_height: f32,
    color: u32,
    bold: bool,
    ui_font: &SharedString,
    window: &Window,
) -> ShapedBlock {
    let mut face = font(ui_font.clone());
    if bold {
        face.weight = FontWeight::SEMIBOLD;
    }
    let mut lines = Vec::new();
    let mut max_w = 0f32;
    let raw_lines: Vec<&str> = if text.is_empty() {
        vec![""]
    } else {
        text.split('\n').collect()
    };
    for line in &raw_lines {
        let s = if line.is_empty() { " " } else { *line };
        let run = TextRun {
            font: face.clone(),
            len: s.len(),
            color: rgb(color).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped =
            window
                .text_system()
                .shape_line(s.to_owned().into(), px(font_size), &[run], None);
        max_w = max_w.max(f32::from(shaped.width));
        lines.push(shaped);
    }
    ShapedBlock {
        height: (lines.len() as f32) * line_height,
        lines,
        width: max_w,
        line_height,
    }
}

#[derive(Clone)]
struct PlacedNode {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    shape: NodeShape,
    label: ShapedBlock,
    fill_color: Option<u32>,
    stroke_color: Option<u32>,
}

#[derive(Clone)]
struct RoutedEdge {
    waypoints: Vec<Point<f32>>,
    is_back: bool,
    style: EdgeStyle,
    arrow: ArrowKind,
    label: Option<(Point<f32>, ShapedBlock)>,
}

#[derive(Clone)]
struct PlacedSubgraph {
    rect: Bounds<f32>,
    title: ShapedLine,
    depth: usize,
}

#[derive(Clone)]
struct LaidFlow {
    size: Size<f32>,
    nodes: Vec<PlacedNode>,
    edges: Vec<RoutedEdge>,
    subgraphs: Vec<PlacedSubgraph>,
}

fn break_cycles_dfs(n: usize, edges: &[FlowEdge]) -> Vec<bool> {
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (ei, e) in edges.iter().enumerate() {
        adj[e.from].push((e.to, ei));
    }
    let mut state = vec![0u8; n]; // 0 = unvisited, 1 = visiting, 2 = done
    let mut is_back = vec![false; edges.len()];

    fn dfs(u: usize, adj: &[Vec<(usize, usize)>], state: &mut [u8], is_back: &mut [bool]) {
        state[u] = 1;
        for &(v, ei) in &adj[u] {
            if state[v] == 1 {
                is_back[ei] = true;
            } else if state[v] == 0 {
                dfs(v, adj, state, is_back);
            }
        }
        state[u] = 2;
    }

    // 按声明顺序起搜：既不破坏无环 DAG，又能把后续指回首节点的循环边识别为回边。
    for u in 0..n {
        if state[u] == 0 {
            dfs(u, &adj, &mut state, &mut is_back);
        }
    }
    is_back
}

fn sugiyama_ranks(n: usize, edges: &[FlowEdge], is_back: &[bool]) -> Vec<usize> {
    let mut ranks = vec![0usize; n];
    // DAG 最长路径：按边松弛，最多迭代 n 轮（必收敛）。
    for _ in 0..n {
        let mut changed = false;
        for (ei, e) in edges.iter().enumerate() {
            if is_back[ei] || e.from == e.to {
                continue;
            }
            if ranks[e.to] <= ranks[e.from] {
                ranks[e.to] = ranks[e.from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    ranks
}

fn node_box_size(shape: NodeShape, shaped: &ShapedBlock, scale: f32) -> (f32, f32) {
    match shape {
        NodeShape::StartState | NodeShape::EndState => (22. * scale, 22. * scale),
        NodeShape::Diamond => (
            (shaped.width * 1.55 + 42. * scale).max(96. * scale),
            (shaped.height + 42. * scale).max(58. * scale),
        ),
        NodeShape::Circle | NodeShape::DoubleCircle => {
            let d = shaped.width.max(shaped.height) + 22. * scale;
            (d.max(44. * scale), d.max(44. * scale))
        }
        NodeShape::Hexagon => (
            (shaped.width + 38. * scale).max(72. * scale),
            (shaped.height + 20. * scale).max(36. * scale),
        ),
        NodeShape::Stadium => (
            (shaped.width + 32. * scale).max(64. * scale),
            (shaped.height + 18. * scale).max(34. * scale),
        ),
        NodeShape::Cylinder => (
            (shaped.width + 30. * scale).max(64. * scale),
            (shaped.height + 26. * scale).max(42. * scale),
        ),
        NodeShape::Parallelogram => (
            (shaped.width + 36. * scale).max(68. * scale),
            (shaped.height + 18. * scale).max(34. * scale),
        ),
        NodeShape::Subroutine => (
            (shaped.width + 36. * scale).max(68. * scale),
            (shaped.height + 18. * scale).max(34. * scale),
        ),
        _ => (
            (shaped.width + 28. * scale).max(60. * scale),
            (shaped.height + 18. * scale).max(34. * scale),
        ),
    }
}

fn shape_anchor_point(
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    shape: NodeShape,
    target: Point<f32>,
    is_horiz: bool,
    dir_sign: f32, // forward: +1, back: -1
    slot_offset: f32,
) -> Point<f32> {
    if matches!(
        shape,
        NodeShape::Circle | NodeShape::DoubleCircle | NodeShape::StartState | NodeShape::EndState
    ) {
        let r = w * 0.5;
        let dx = target.x - cx;
        let dy = target.y - cy;
        let len = (dx * dx + dy * dy).sqrt().max(1.);
        return point(cx + dx / len * r, cy + dy / len * r);
    }
    if shape == NodeShape::Diamond {
        let dx = target.x - cx;
        let dy = target.y - cy;
        if !is_horiz {
            if dx.abs() > w * 0.45 && dy.abs() > 4. {
                let x = if dx > 0. { cx + w * 0.5 } else { cx - w * 0.5 };
                return point(x, cy);
            }
            let y = if dir_sign > 0. {
                cy + h * 0.5
            } else {
                cy - h * 0.5
            };
            return point(cx + slot_offset * 0.25, y);
        } else {
            if dy.abs() > h * 0.45 && dx.abs() > 4. {
                let y = if dy > 0. { cy + h * 0.5 } else { cy - h * 0.5 };
                return point(cx, y);
            }
            let x = if dir_sign > 0. {
                cx + w * 0.5
            } else {
                cx - w * 0.5
            };
            return point(x, cy + slot_offset * 0.25);
        }
    }
    if is_horiz {
        let x = if dir_sign > 0. {
            cx + w * 0.5
        } else {
            cx - w * 0.5
        };
        let clamped_off = slot_offset.clamp(-h * 0.34, h * 0.34);
        point(x, cy + clamped_off)
    } else {
        let y = if dir_sign > 0. {
            cy + h * 0.5
        } else {
            cy - h * 0.5
        };
        let clamped_off = slot_offset.clamp(-w * 0.34, w * 0.34);
        point(cx + clamped_off, y)
    }
}

fn layout_flow(
    graph: &FlowGraph,
    scale: f32,
    ui_font: &SharedString,
    p: Theme,
    window: &Window,
) -> LaidFlow {
    let n = graph.nodes.len();
    let font_size = 13. * scale;
    let line_h = 18. * scale;
    let edge_font_size = 11.5 * scale;
    let edge_line_h = 15. * scale;
    let ink = p.text;
    let sub_ink = p.sub;

    let mut placed_nodes = Vec::with_capacity(n);
    for node in &graph.nodes {
        let shaped = shape_multiline(&node.label, font_size, line_h, ink, false, ui_font, window);
        let (w, h) = node_box_size(node.shape, &shaped, scale);
        placed_nodes.push(PlacedNode {
            x: 0.,
            y: 0.,
            w,
            h,
            shape: node.shape,
            label: shaped,
            fill_color: node.fill_color,
            stroke_color: node.stroke_color,
        });
    }

    let is_back = break_cycles_dfs(n, &graph.edges);
    let ranks = sugiyama_ranks(n, &graph.edges, &is_back);
    let max_rank = ranks.iter().copied().max().unwrap_or(0);

    // 为跨越多层的正向边插入虚拟节点，避免连线穿过中间节点。
    #[derive(Clone)]
    struct VNode {
        rank: usize,
        cross_w: f32,
        cross_h: f32,
        x_center: f32,
    }
    let mut vnodes: Vec<VNode> = (0..n)
        .map(|i| {
            let (cw, ch) = if graph.direction.is_horizontal() {
                (placed_nodes[i].h, placed_nodes[i].w)
            } else {
                (placed_nodes[i].w, placed_nodes[i].h)
            };
            VNode {
                rank: ranks[i],
                cross_w: cw,
                cross_h: ch,
                x_center: 0.,
            }
        })
        .collect();

    let mut edge_chains: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut dag_adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut dag_rev: Vec<Vec<usize>> = vec![Vec::new(); n];

    for (ei, e) in graph.edges.iter().enumerate() {
        if is_back[ei] || e.from == e.to {
            continue;
        }
        let r0 = ranks[e.from];
        let r1 = ranks[e.to];
        let mut chain = Vec::with_capacity(r1 - r0 + 1);
        chain.push(e.from);
        for r in (r0 + 1)..r1 {
            let v_idx = vnodes.len();
            vnodes.push(VNode {
                rank: r,
                cross_w: 22. * scale,
                cross_h: 12. * scale,
                x_center: 0.,
            });
            dag_adj.push(Vec::new());
            dag_rev.push(Vec::new());
            chain.push(v_idx);
        }
        chain.push(e.to);
        for pair in chain.windows(2) {
            dag_adj[pair[0]].push(pair[1]);
            dag_rev[pair[1]].push(pair[0]);
        }
        edge_chains.push((ei, chain));
    }

    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (vi, vn) in vnodes.iter().enumerate() {
        layers[vn.rank].push(vi);
    }

    // 4 轮正反向重心排序，减少跨层交叉。
    let mut pos_in_layer = vec![0f32; vnodes.len()];
    let sync_pos = |layers: &[Vec<usize>], pos: &mut [f32]| {
        for layer in layers {
            for (idx, &v) in layer.iter().enumerate() {
                pos[v] = idx as f32;
            }
        }
    };
    sync_pos(&layers, &mut pos_in_layer);
    for _ in 0..4 {
        for r in 1..=max_rank {
            layers[r].sort_by(|&a, &b| {
                let ba = avg_neighbor(&dag_rev[a], &pos_in_layer, pos_in_layer[a]);
                let bb = avg_neighbor(&dag_rev[b], &pos_in_layer, pos_in_layer[b]);
                ba.total_cmp(&bb).then_with(|| a.cmp(&b))
            });
            for (idx, &v) in layers[r].iter().enumerate() {
                pos_in_layer[v] = idx as f32;
            }
        }
        for r in (0..max_rank).rev() {
            layers[r].sort_by(|&a, &b| {
                let ba = avg_neighbor(&dag_adj[a], &pos_in_layer, pos_in_layer[a]);
                let bb = avg_neighbor(&dag_adj[b], &pos_in_layer, pos_in_layer[b]);
                ba.total_cmp(&bb).then_with(|| a.cmp(&b))
            });
            for (idx, &v) in layers[r].iter().enumerate() {
                pos_in_layer[v] = idx as f32;
            }
        }
    }

    // 为带有文字标签的边预留更充足的层距。
    let edge_labels: Vec<Option<ShapedBlock>> = graph
        .edges
        .iter()
        .map(|e| {
            (!e.label.is_empty()).then(|| {
                shape_multiline(
                    &e.label,
                    edge_font_size,
                    edge_line_h,
                    sub_ink,
                    false,
                    ui_font,
                    window,
                )
            })
        })
        .collect();

    let base_rank_gap = 48. * scale;
    let mut rank_gaps = vec![base_rank_gap; max_rank];
    for &(ei, ref chain) in &edge_chains {
        if let Some(lbl) = &edge_labels[ei]
            && let Some(r0) = chain.first().map(|&v| vnodes[v].rank)
            && r0 < rank_gaps.len()
        {
            rank_gaps[r0] = rank_gaps[r0].max(lbl.height + 36. * scale);
        }
    }

    // 计算每层主轴厚度与横向 X 坐标。
    let col_gap = 34. * scale;
    for r in 0..=max_rank {
        let total_w: f32 = layers[r].iter().map(|&v| vnodes[v].cross_w).sum::<f32>()
            + (layers[r].len().saturating_sub(1) as f32) * col_gap;
        let mut cursor = -total_w * 0.5;
        for &v in &layers[r] {
            let w = vnodes[v].cross_w;
            vnodes[v].x_center = cursor + w * 0.5;
            cursor += w + col_gap;
        }
    }
    // 轻量向父/子均值拉齐，保持单链垂直与居中（防重叠）。
    for _ in 0..3 {
        for r in 0..=max_rank {
            let len = layers[r].len();
            if len == 0 {
                continue;
            }
            for i in 0..len {
                let v = layers[r][i];
                let mut sum = 0f32;
                let mut cnt = 0usize;
                for &p_idx in &dag_rev[v] {
                    sum += vnodes[p_idx].x_center;
                    cnt += 1;
                }
                for &c_idx in &dag_adj[v] {
                    sum += vnodes[c_idx].x_center;
                    cnt += 1;
                }
                if cnt > 0 {
                    let target = sum / cnt as f32;
                    vnodes[v].x_center = vnodes[v].x_center * 0.4 + target * 0.6;
                }
            }
            // 从左到右推开，严格保证间距 >= col_gap。
            for i in 1..len {
                let prev = layers[r][i - 1];
                let cur = layers[r][i];
                let min_x = vnodes[prev].x_center
                    + (vnodes[prev].cross_w + vnodes[cur].cross_w) * 0.5
                    + col_gap;
                if vnodes[cur].x_center < min_x {
                    vnodes[cur].x_center = min_x;
                }
            }
        }
    }

    let mut rank_thickness = vec![0f32; max_rank + 1];
    for vn in &vnodes {
        rank_thickness[vn.rank] = rank_thickness[vn.rank].max(vn.cross_h);
    }
    let mut rank_centers = vec![0f32; max_rank + 1];
    let mut main_cursor = 0f32;
    for r in 0..=max_rank {
        let th = rank_thickness[r];
        rank_centers[r] = main_cursor + th * 0.5;
        main_cursor += th + rank_gaps.get(r).copied().unwrap_or(0.);
    }
    let main_span = main_cursor;

    // 映射抽象坐标 (cross, main) 到实际画面坐标 (x, y)。
    let to_canvas = |cross: f32, main: f32| -> Point<f32> {
        match graph.direction {
            Direction::Td => point(cross, main),
            Direction::Bt => point(cross, main_span - main),
            Direction::Lr => point(main, cross),
            Direction::Rl => point(main_span - main, cross),
        }
    };

    for i in 0..n {
        let pt = to_canvas(vnodes[i].x_center, rank_centers[vnodes[i].rank]);
        placed_nodes[i].x = pt.x - placed_nodes[i].w * 0.5;
        placed_nodes[i].y = pt.y - placed_nodes[i].h * 0.5;
    }

    let mut v_pos: Vec<Point<f32>> = vnodes
        .iter()
        .map(|vn| to_canvas(vn.x_center, rank_centers[vn.rank]))
        .collect();

    // 统计出入边槽位偏置，避免同一点出发的多条线贴在一起。
    let mut out_buckets: Vec<Vec<(usize, f32)>> = vec![Vec::new(); n];
    let mut in_buckets: Vec<Vec<(usize, f32)>> = vec![Vec::new(); n];
    let is_horiz = graph.direction.is_horizontal();
    for &(ei, ref chain) in &edge_chains {
        let next_pt = v_pos[chain[1]];
        let prev_pt = v_pos[chain[chain.len() - 2]];
        out_buckets[chain[0]].push((ei, if is_horiz { next_pt.y } else { next_pt.x }));
        in_buckets[*chain.last().unwrap()].push((ei, if is_horiz { prev_pt.y } else { prev_pt.x }));
    }
    let mut out_offset = HashMap::new();
    for b in &mut out_buckets {
        b.sort_by(|a, c| a.1.total_cmp(&c.1));
        let len = b.len();
        for (slot, &(ei, _)) in b.iter().enumerate() {
            let off = if len <= 1 {
                0.
            } else {
                (slot as f32 - (len - 1) as f32 * 0.5) * 14. * scale
            };
            out_offset.insert(ei, off);
        }
    }
    let mut in_offset = HashMap::new();
    for b in &mut in_buckets {
        b.sort_by(|a, c| a.1.total_cmp(&c.1));
        let len = b.len();
        for (slot, &(ei, _)) in b.iter().enumerate() {
            let off = if len <= 1 {
                0.
            } else {
                (slot as f32 - (len - 1) as f32 * 0.5) * 14. * scale
            };
            in_offset.insert(ei, off);
        }
    }

    let dir_sign = match graph.direction {
        Direction::Td | Direction::Lr => 1.,
        Direction::Bt | Direction::Rl => -1.,
    };

    let mut routed_edges = Vec::with_capacity(graph.edges.len());
    for &(ei, ref chain) in &edge_chains {
        let e = &graph.edges[ei];
        let u = &placed_nodes[e.from];
        let v = &placed_nodes[e.to];
        let u_center = point(u.x + u.w * 0.5, u.y + u.h * 0.5);
        let v_center = point(v.x + v.w * 0.5, v.y + v.h * 0.5);
        let first_hop = if chain.len() > 2 {
            v_pos[chain[1]]
        } else {
            v_center
        };
        let last_hop = if chain.len() > 2 {
            v_pos[chain[chain.len() - 2]]
        } else {
            u_center
        };

        let start_pt = shape_anchor_point(
            u_center.x,
            u_center.y,
            u.w,
            u.h,
            u.shape,
            first_hop,
            is_horiz,
            dir_sign,
            out_offset.get(&ei).copied().unwrap_or(0.),
        );
        let end_pt = shape_anchor_point(
            v_center.x,
            v_center.y,
            v.w,
            v.h,
            v.shape,
            last_hop,
            is_horiz,
            -dir_sign,
            in_offset.get(&ei).copied().unwrap_or(0.),
        );

        let mut waypoints = Vec::with_capacity(chain.len());
        waypoints.push(start_pt);
        for &mid in &chain[1..chain.len() - 1] {
            waypoints.push(v_pos[mid]);
        }
        waypoints.push(end_pt);

        let label = edge_labels[ei].as_ref().map(|blk| {
            let p0 = waypoints[0];
            let p1 = waypoints[1];
            let t = if waypoints.len() > 2 { 0.46 } else { 0.44 };
            let anchor = point(p0.x + (p1.x - p0.x) * t, p0.y + (p1.y - p0.y) * t);
            (anchor, blk.clone())
        });

        routed_edges.push(RoutedEdge {
            waypoints,
            is_back: false,
            style: e.style,
            arrow: e.arrow,
            label,
        });
    }

    // 计算子图包络与回边外缘参考边界。
    let mut subgraphs = Vec::new();
    let mut node_min_x = placed_nodes.iter().map(|n| n.x).fold(f32::MAX, f32::min);
    let mut node_min_y = placed_nodes.iter().map(|n| n.y).fold(f32::MAX, f32::min);
    let mut node_max_x = placed_nodes
        .iter()
        .map(|n| n.x + n.w)
        .fold(f32::MIN, f32::max);
    let mut node_max_y = placed_nodes
        .iter()
        .map(|n| n.y + n.h)
        .fold(f32::MIN, f32::max);

    for sg in &graph.subgraphs {
        if sg.nodes.is_empty() {
            continue;
        }
        let mut depth = 0usize;
        let mut cur = sg.parent;
        while let Some(p_idx) = cur {
            depth += 1;
            cur = graph.subgraphs.get(p_idx).and_then(|s| s.parent);
        }
        let extra = (MAX_SUBGRAPH_DEPTH.saturating_sub(depth) as f32) * 0.;
        let pad = 16. * scale + (depth as f32) * 4. * scale + extra;
        let top_pad = pad + 22. * scale;
        let min_x = sg
            .nodes
            .iter()
            .map(|&i| placed_nodes[i].x)
            .fold(f32::MAX, f32::min)
            - pad;
        let min_y = sg
            .nodes
            .iter()
            .map(|&i| placed_nodes[i].y)
            .fold(f32::MAX, f32::min)
            - top_pad;
        let max_x = sg
            .nodes
            .iter()
            .map(|&i| placed_nodes[i].x + placed_nodes[i].w)
            .fold(f32::MIN, f32::max)
            + pad;
        let max_y = sg
            .nodes
            .iter()
            .map(|&i| placed_nodes[i].y + placed_nodes[i].h)
            .fold(f32::MIN, f32::max)
            + pad;

        let title_str = if sg.title.is_empty() {
            sg.id.as_str()
        } else {
            sg.title.as_str()
        };
        let mut face = font(ui_font.clone());
        face.weight = FontWeight::MEDIUM;
        let title_run = TextRun {
            font: face,
            len: title_str.len(),
            color: rgb(sub_ink).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let title_line = window.text_system().shape_line(
            title_str.to_owned().into(),
            px(11.5 * scale),
            &[title_run],
            None,
        );
        let rect_w = (max_x - min_x).max(f32::from(title_line.width) + pad * 2.);
        node_min_x = node_min_x.min(min_x);
        node_min_y = node_min_y.min(min_y);
        node_max_x = node_max_x.max(min_x + rect_w);
        node_max_y = node_max_y.max(max_y);

        subgraphs.push(PlacedSubgraph {
            rect: Bounds::new(point(min_x, min_y), size(rect_w, max_y - min_y)),
            title: title_line,
            depth,
        });
    }
    subgraphs.sort_by_key(|s| s.depth);

    // 反向回边或自环沿外缘弧线绕行，不穿透内部。
    let mut back_lane = 0usize;
    for (ei, e) in graph.edges.iter().enumerate() {
        if !is_back[ei] && e.from != e.to {
            continue;
        }
        let u = &placed_nodes[e.from];
        let v = &placed_nodes[e.to];
        let lane_off = 28. * scale + (back_lane as f32) * 24. * scale;
        back_lane += 1;
        if is_horiz {
            let y_outer = node_max_y + lane_off;
            node_max_y = node_max_y.max(y_outer + 18. * scale);
            let p0 = point(u.x + u.w * 0.5, u.y + u.h);
            let p1 = point(p0.x, y_outer);
            let p2 = point(v.x + v.w * 0.5, y_outer);
            let p3 = point(v.x + v.w * 0.5, v.y + v.h);
            let label = edge_labels[ei]
                .as_ref()
                .map(|blk| (point((p1.x + p2.x) * 0.5, y_outer), blk.clone()));
            routed_edges.push(RoutedEdge {
                waypoints: vec![p0, p1, p2, p3],
                is_back: true,
                style: e.style,
                arrow: e.arrow,
                label,
            });
        } else {
            let x_outer = node_max_x + lane_off;
            node_max_x = node_max_x.max(x_outer + 26. * scale);
            let p0 = point(u.x + u.w, u.y + u.h * 0.5);
            let p1 = point(x_outer, p0.y);
            let p2 = point(x_outer, v.y + v.h * 0.5);
            let p3 = point(v.x + v.w, v.y + v.h * 0.5);
            let label = edge_labels[ei]
                .as_ref()
                .map(|blk| (point(x_outer, (p1.y + p2.y) * 0.5), blk.clone()));
            routed_edges.push(RoutedEdge {
                waypoints: vec![p0, p1, p2, p3],
                is_back: true,
                style: e.style,
                arrow: e.arrow,
                label,
            });
        }
    }

    // 统一平移到从 (pad, pad) 开始的正坐标空间。
    for re in &routed_edges {
        if let Some((pt, lbl)) = &re.label {
            node_min_x = node_min_x.min(pt.x - lbl.width * 0.5 - 6. * scale);
            node_max_x = node_max_x.max(pt.x + lbl.width * 0.5 + 6. * scale);
            node_min_y = node_min_y.min(pt.y - lbl.height * 0.5 - 4. * scale);
            node_max_y = node_max_y.max(pt.y + lbl.height * 0.5 + 4. * scale);
        }
    }
    let outer_pad = 18. * scale;
    let shift_x = outer_pad - node_min_x;
    let shift_y = outer_pad - node_min_y;
    for node in &mut placed_nodes {
        node.x += shift_x;
        node.y += shift_y;
    }
    for sg in &mut subgraphs {
        sg.rect.origin.x += shift_x;
        sg.rect.origin.y += shift_y;
    }
    for re in &mut routed_edges {
        for pt in &mut re.waypoints {
            pt.x += shift_x;
            pt.y += shift_y;
        }
        if let Some((pt, _)) = &mut re.label {
            pt.x += shift_x;
            pt.y += shift_y;
        }
    }
    for pt in &mut v_pos {
        pt.x += shift_x;
        pt.y += shift_y;
    }

    LaidFlow {
        size: size(
            (node_max_x - node_min_x + outer_pad * 2.).max(120. * scale),
            (node_max_y - node_min_y + outer_pad * 2.).max(80. * scale),
        ),
        nodes: placed_nodes,
        edges: routed_edges,
        subgraphs,
    }
}

fn avg_neighbor(neighbors: &[usize], pos: &[f32], fallback: f32) -> f32 {
    if neighbors.is_empty() {
        return fallback;
    }
    let sum: f32 = neighbors.iter().map(|&v| pos[v]).sum();
    sum / neighbors.len() as f32
}

// 时序图布局
#[derive(Clone)]
struct PlacedParticipant {
    cx: f32,
    w: f32,
    h: f32,
    is_actor: bool,
    label: ShapedBlock,
}

#[derive(Clone)]
enum PlacedSeqRow {
    Message {
        from_x: f32,
        to_x: f32,
        y: f32,
        self_loop: bool,
        dashed: bool,
        kind: SeqArrowKind,
        label: ShapedBlock,
    },
    Note {
        rect: Bounds<f32>,
        label: ShapedBlock,
    },
}

#[derive(Clone)]
struct PlacedSeqActivation {
    rect: Bounds<f32>,
}

#[derive(Clone)]
struct PlacedSeqGroup {
    rect: Bounds<f32>,
    badge: ShapedLine,
    label: Option<ShapedLine>,
    dividers: Vec<(f32, Option<ShapedLine>)>,
}

#[derive(Clone)]
struct LaidSeq {
    size: Size<f32>,
    top_y: f32,
    bottom_y: f32,
    lifeline_top: f32,
    lifeline_bottom: f32,
    participants: Vec<PlacedParticipant>,
    rows: Vec<PlacedSeqRow>,
    activations: Vec<PlacedSeqActivation>,
    groups: Vec<PlacedSeqGroup>,
}

fn layout_sequence(
    seq: &SeqGraph,
    scale: f32,
    ui_font: &SharedString,
    p: Theme,
    window: &Window,
) -> LaidSeq {
    let np = seq.participants.len();
    let font_size = 13. * scale;
    let line_h = 18. * scale;
    let small_size = 12. * scale;
    let small_h = 16. * scale;

    let mut placed_p = Vec::with_capacity(np);
    for part in &seq.participants {
        let shaped = shape_multiline(
            &part.label,
            font_size,
            line_h,
            p.text,
            true,
            ui_font,
            window,
        );
        let w = (shaped.width + 28. * scale).max(76. * scale);
        let h = if part.is_actor {
            42. * scale + shaped.height
        } else {
            (shaped.height + 16. * scale).max(34. * scale)
        };
        placed_p.push(PlacedParticipant {
            cx: 0.,
            w,
            h,
            is_actor: part.is_actor,
            label: shaped,
        });
    }

    // 预排所有消息/注释文本宽度，反推相邻参与者的最小列距避免字压线。
    let mut min_span_gap = vec![120. * scale; np.saturating_sub(1)];
    for i in 0..np.saturating_sub(1) {
        min_span_gap[i] =
            min_span_gap[i].max((placed_p[i].w + placed_p[i + 1].w) * 0.5 + 28. * scale);
    }
    let mut row_shapes: Vec<ShapedBlock> = Vec::with_capacity(seq.rows.len());
    for row in &seq.rows {
        match row {
            SeqRow::Message {
                from, to, label, ..
            } => {
                let blk =
                    shape_multiline(label, small_size, small_h, p.text, false, ui_font, window);
                let lo = (*from).min(*to);
                let hi = (*from).max(*to);
                if hi > lo {
                    let spans = (hi - lo) as f32;
                    let each = (blk.width + 36. * scale) / spans;
                    for slot in &mut min_span_gap[lo..hi] {
                        *slot = slot.max(each);
                    }
                }
                row_shapes.push(blk);
            }
            SeqRow::Note { text, .. } => {
                row_shapes.push(shape_multiline(
                    text, small_size, small_h, p.sub, false, ui_font, window,
                ));
            }
        }
    }

    let pad_x = 24. * scale;
    let pad_y = 18. * scale;
    let mut cx_cur = pad_x + placed_p[0].w * 0.5;
    placed_p[0].cx = cx_cur;
    for i in 1..np {
        cx_cur += min_span_gap[i - 1];
        placed_p[i].cx = cx_cur;
    }

    let max_p_h = placed_p.iter().map(|pp| pp.h).fold(34. * scale, f32::max);
    let top_y = pad_y;
    let lifeline_top = top_y + max_p_h;

    let mut row_y_starts = Vec::with_capacity(seq.rows.len() + 1);
    let mut y_cur = lifeline_top + 28. * scale;

    // 若组起点正好在某行前，为组头保留额外高度。
    let mut row_top_extra = vec![0f32; seq.rows.len() + 1];
    for g in &seq.groups {
        row_top_extra[g.start_row.min(seq.rows.len())] += 26. * scale;
        for &(div_row, _) in &g.dividers {
            row_top_extra[div_row.min(seq.rows.len())] += 22. * scale;
        }
    }

    let mut placed_rows = Vec::with_capacity(seq.rows.len());
    let mut max_right = placed_p.last().map_or(200., |pp| pp.cx + pp.w * 0.5) + pad_x;
    for (rix, row) in seq.rows.iter().enumerate() {
        y_cur += row_top_extra[rix];
        row_y_starts.push(y_cur);
        let blk = row_shapes[rix].clone();
        match row {
            SeqRow::Message {
                from,
                to,
                dashed,
                kind,
                ..
            } => {
                let fx = placed_p[*from].cx;
                let tx = placed_p[*to].cx;
                let self_loop = from == to;
                let step_h = if self_loop {
                    (blk.height + 34. * scale).max(46. * scale)
                } else {
                    (blk.height + 28. * scale).max(38. * scale)
                };
                let arrow_y = y_cur + blk.height + 6. * scale;
                if self_loop {
                    max_right = max_right.max(fx + 52. * scale + blk.width + pad_x);
                }
                placed_rows.push(PlacedSeqRow::Message {
                    from_x: fx,
                    to_x: tx,
                    y: arrow_y,
                    self_loop,
                    dashed: *dashed,
                    kind: *kind,
                    label: blk,
                });
                y_cur += step_h;
            }
            SeqRow::Note {
                pos,
                left_p,
                right_p,
                ..
            } => {
                let note_w = (blk.width + 20. * scale).max(64. * scale);
                let note_h = (blk.height + 14. * scale).max(28. * scale);
                let x = match pos {
                    NotePos::LeftOf => placed_p[*left_p].cx - note_w - 14. * scale,
                    NotePos::RightOf => placed_p[*left_p].cx + 14. * scale,
                    NotePos::Over => {
                        let c1 = placed_p[*left_p].cx;
                        let c2 = placed_p[*right_p].cx;
                        let span_w = (c2 - c1).abs() + 44. * scale;
                        let w = note_w.max(span_w);
                        (c1 + c2) * 0.5 - w * 0.5
                    }
                };
                let final_w = if *pos == NotePos::Over {
                    let c1 = placed_p[*left_p].cx;
                    let c2 = placed_p[*right_p].cx;
                    note_w.max((c2 - c1).abs() + 44. * scale)
                } else {
                    note_w
                };
                max_right = max_right.max(x + final_w + pad_x);
                placed_rows.push(PlacedSeqRow::Note {
                    rect: Bounds::new(point(x, y_cur), size(final_w, note_h)),
                    label: blk,
                });
                y_cur += note_h + 16. * scale;
            }
        }
    }
    row_y_starts.push(y_cur + row_top_extra[seq.rows.len()]);

    let lifeline_bottom = row_y_starts.last().copied().unwrap_or(lifeline_top) + 18. * scale;
    let bottom_y = lifeline_bottom;
    let total_h = bottom_y + max_p_h + pad_y;

    let act_w = 10. * scale;
    let activations = seq
        .activations
        .iter()
        .map(|a| {
            let y0 = match placed_rows.get(a.start_row) {
                Some(PlacedSeqRow::Message { y, .. }) => *y - 4. * scale,
                _ => row_y_starts[a.start_row.min(row_y_starts.len() - 1)],
            };
            let y1 = match placed_rows.get(a.end_row) {
                Some(PlacedSeqRow::Message { y, self_loop, .. }) => {
                    *y + if *self_loop { 24. * scale } else { 8. * scale }
                }
                _ => y0 + 24. * scale,
            };
            let x = placed_p[a.participant].cx - act_w * 0.5 + (a.level as f32) * 4. * scale;
            PlacedSeqActivation {
                rect: Bounds::new(point(x, y0), size(act_w, (y1 - y0).max(16. * scale))),
            }
        })
        .collect();

    let groups = seq
        .groups
        .iter()
        .map(|g| {
            let s_row = g.start_row.min(row_y_starts.len() - 1);
            let e_row = g.end_row.min(row_y_starts.len() - 1);
            let y0 = row_y_starts[s_row] - 24. * scale - (g.depth as f32) * 4. * scale;
            let y1 = row_y_starts[e_row] - 8. * scale + (g.depth as f32) * 4. * scale;
            let x0 = pad_x * 0.5 + (g.depth as f32) * 6. * scale;
            let x1 = max_right - pad_x * 0.5 - (g.depth as f32) * 6. * scale;
            let mut b_font = font(ui_font.clone());
            b_font.weight = FontWeight::SEMIBOLD;
            let badge = window.text_system().shape_line(
                g.kind.clone().into(),
                px(11. * scale),
                &[TextRun {
                    font: b_font,
                    len: g.kind.len(),
                    color: rgb(p.text).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            let l_font = font(ui_font.clone());
            let label = (!g.label.is_empty()).then(|| {
                let txt = format!("[{}]", g.label);
                window.text_system().shape_line(
                    txt.clone().into(),
                    px(11.5 * scale),
                    &[TextRun {
                        font: l_font.clone(),
                        len: txt.len(),
                        color: rgb(p.sub).into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                )
            });
            let dividers = g
                .dividers
                .iter()
                .map(|(d_row, txt)| {
                    let dy = row_y_starts[(*d_row).min(row_y_starts.len() - 1)] - 18. * scale;
                    let dl = (!txt.is_empty()).then(|| {
                        let s = format!("[{txt}]");
                        window.text_system().shape_line(
                            s.clone().into(),
                            px(11.5 * scale),
                            &[TextRun {
                                font: l_font.clone(),
                                len: s.len(),
                                color: rgb(p.sub).into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            }],
                            None,
                        )
                    });
                    (dy, dl)
                })
                .collect();
            PlacedSeqGroup {
                rect: Bounds::new(point(x0, y0), size((x1 - x0).max(80.), (y1 - y0).max(40.))),
                badge,
                label,
                dividers,
            }
        })
        .collect();

    LaidSeq {
        size: size(max_right.max(220. * scale), total_h.max(120. * scale)),
        top_y,
        bottom_y,
        lifeline_top,
        lifeline_bottom,
        participants: placed_p,
        rows: placed_rows,
        activations,
        groups,
    }
}

mod canvas;
pub(super) use canvas::mermaid_element;

// ============================================================================
// Mermaid 放大查看灯箱（与 gallery::picture_view 一致的交互习惯）
// ============================================================================

impl crate::workspace::Workspace {
    pub(super) fn open_mermaid_zoom(&mut self, source: String, cx: &mut Context<Self>) {
        self.mermaid_zoom = Some(MermaidZoom { source, scale: 1.0 });
        cx.notify();
    }

    pub(super) fn close_mermaid_zoom(&mut self, cx: &mut Context<Self>) {
        if self.mermaid_zoom.take().is_some() {
            cx.notify();
        }
    }

    fn step_mermaid_zoom(&mut self, delta: f32, reset: bool, cx: &mut Context<Self>) {
        let Some(zoom) = &mut self.mermaid_zoom else {
            return;
        };
        zoom.scale = if reset {
            1.0
        } else {
            (zoom.scale + delta).clamp(SCALE_MIN, SCALE_MAX)
        };
        cx.notify();
    }

    pub(crate) fn mermaid_zoom_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.mermaid_zoom.is_none() {
            return false;
        }
        match event.keystroke.key.as_str() {
            "escape" if !event.is_held => self.close_mermaid_zoom(cx),
            "+" | "=" => self.step_mermaid_zoom(SCALE_STEP, false, cx),
            "-" => self.step_mermaid_zoom(-SCALE_STEP, false, cx),
            "0" => self.step_mermaid_zoom(0., true, cx),
            _ => {}
        }
        true
    }

    pub(crate) fn mermaid_zoom_view(
        &self,
        p: Theme,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let zoom = self.mermaid_zoom.as_ref()?;
        let diagram = parse(&zoom.source).ok().map(Arc::new)?;
        let ui_font: SharedString = self.interface_font().to_owned().into();
        let pct = format!("{}%", (zoom.scale * 100.).round() as i32);

        let tool_btn = |id: &'static str, label: &'static str| {
            row()
                .id(id)
                .h(px(26.))
                .px(px(9.))
                .justify_center()
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .hover(move |s| s.bg(rgb(mix(p.panel, p.text, 8))))
                .cursor_pointer()
                .child(text(label, 12., p.text))
        };

        let max_w = (f32::from(viewport.width) - 80.).max(320.);
        let max_h = (f32::from(viewport.height) - 110.).max(240.);

        Some(
            col()
                .id("chat-mermaid-zoom")
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .px(px(32.))
                .py(px(28.))
                .bg(rgba(0x000000a8))
                .on_click(cx.listener(|ui, _, _, cx| ui.close_mermaid_zoom(cx)))
                .child(
                    col()
                        .id("chat-mermaid-zoom-card")
                        .w(px(max_w))
                        .max_h(px(max_h))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.bg))
                        .shadow_lg()
                        .overflow_hidden()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            row()
                                .h(px(40.))
                                .px(px(14.))
                                .gap(px(8.))
                                .border_b_1()
                                .border_color(rgb(p.line))
                                .bg(rgb(mix(p.bg, p.text, 2)))
                                .child(
                                    text("Mermaid", 13., p.text).font_weight(FontWeight::SEMIBOLD),
                                )
                                .child(
                                    text(diagram_kind_label(&diagram), 11., p.muted)
                                        .px(px(6.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(mix(p.bg, p.text, 6))),
                                )
                                .child(div().flex_1())
                                .child(tool_btn("mermaid-zoom-out", "−").on_click(cx.listener(
                                    |ui, _, _, cx| {
                                        ui.step_mermaid_zoom(-SCALE_STEP, false, cx);
                                    },
                                )))
                                .child(
                                    row()
                                        .w(px(42.))
                                        .justify_center()
                                        .child(text(pct, 12., p.sub)),
                                )
                                .child(tool_btn("mermaid-zoom-in", "+").on_click(cx.listener(
                                    |ui, _, _, cx| {
                                        ui.step_mermaid_zoom(SCALE_STEP, false, cx);
                                    },
                                )))
                                .child(tool_btn("mermaid-zoom-reset", "1:1").on_click(cx.listener(
                                    |ui, _, _, cx| {
                                        ui.step_mermaid_zoom(0., true, cx);
                                    },
                                )))
                                .child(
                                    row()
                                        .id("mermaid-zoom-close")
                                        .size(px(26.))
                                        .justify_center()
                                        .rounded(px(6.))
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(rgb(mix(p.bg, p.text, 8))))
                                        .child(icon(CROSS, 14., p.muted))
                                        .on_click(cx.listener(|ui, _, _, cx| {
                                            ui.close_mermaid_zoom(cx);
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .id("mermaid-zoom-scroll")
                                .flex_1()
                                .min_h(px(180.))
                                .w_full()
                                .overflow_scroll()
                                .p(px(16.))
                                .child(row().min_w_full().justify_center().child(mermaid_element(
                                    ElementId::Name("mermaid-zoom-canvas".into()),
                                    diagram,
                                    zoom.scale * self.ui_font_scale(),
                                    ui_font,
                                    p,
                                ))),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_screenshot_chinese_flowchart_and_allocates_dummy_ranks() {
        let src = r#"
flowchart TD
  A([开始]) --> B[准备出门]
  B --> C{带伞了吗？}
  C -- 带了 --> D[放心出发]
  C -- 没带 --> E[看看天气]
  E --> F{正在下雨吗？}
  F -- 是 --> G[回去拿伞]
  F -- 否 --> D
  G --> D
  D --> H([结束])
"#;
        let Diagram::Flow(fg) = parse(src).expect("parse flowchart") else {
            panic!("expected Flow");
        };
        assert_eq!(fg.direction, Direction::Td);
        assert_eq!(fg.nodes.len(), 8);
        assert_eq!(fg.edges.len(), 9);
        assert_eq!(fg.nodes[0].shape, NodeShape::Stadium);
        assert_eq!(fg.nodes[0].label, "开始");
        assert_eq!(fg.nodes[2].shape, NodeShape::Diamond);
        assert_eq!(fg.nodes[2].label, "带伞了吗？");

        let labels: Vec<&str> = fg.edges.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["", "", "带了", "没带", "", "是", "否", "", ""]);

        let is_back = break_cycles_dfs(fg.nodes.len(), &fg.edges);
        assert!(is_back.iter().all(|&b| !b));
        let ranks = sugiyama_ranks(fg.nodes.len(), &fg.edges, &is_back);
        // C(2) -> D(6), F(4) -> D(6) 均跨越中间节点，需要虚拟节点分道。
        assert_eq!(ranks[2], 2);
        assert_eq!(ranks[3], 6);
        assert!(ranks[3] - ranks[2] > 1);
        assert!(ranks[3] - ranks[5] > 1);
    }

    #[test]
    fn parses_flowchart_variants_subgraphs_fanout_and_cycles() {
        let src = r#"
graph LR
  subgraph S1 [核心流程]
    A[请求<br/>进入] & B((网关)) -->|校验| C{{鉴权}}
    C -. 失败 .-> Err[/拒绝/]
    C == 通过 ==> Srv[(数据库)]
  end
  Srv --> A
"#;
        let Diagram::Flow(fg) = parse(src).expect("parse variant flowchart") else {
            panic!("expected Flow");
        };
        assert_eq!(fg.direction, Direction::Lr);
        assert_eq!(fg.subgraphs.len(), 1);
        assert_eq!(fg.subgraphs[0].title, "核心流程");
        assert_eq!(fg.nodes[0].label, "请求\n进入");
        assert_eq!(fg.nodes[1].shape, NodeShape::Circle);
        assert_eq!(fg.nodes[2].shape, NodeShape::Hexagon);
        assert_eq!(fg.nodes[3].shape, NodeShape::Parallelogram);
        assert_eq!(fg.nodes[4].shape, NodeShape::Cylinder);
        assert_eq!(fg.edges.len(), 5);
        assert_eq!(fg.edges[2].style, EdgeStyle::Dotted);
        assert_eq!(fg.edges[3].style, EdgeStyle::Thick);

        let is_back = break_cycles_dfs(fg.nodes.len(), &fg.edges);
        assert!(is_back[4]);
        let ranks = sugiyama_ranks(fg.nodes.len(), &fg.edges, &is_back);
        assert_eq!(ranks[0], 0);
    }

    #[test]
    fn parses_sequence_diagram_with_notes_groups_and_activations() {
        let src = r#"
sequenceDiagram
  actor U as 用户
  participant C as 客户端
  participant S as 服务端
  U->>+C: 发送请求
  C-->>S: 查询状态
  Note over C,S: 并发检查缓存
  alt 命中
    S-->>C: 返回结果
  else 未命中
    S->>S: 回源加载
    S->>-C: 写入并响应
  end
"#;
        let Diagram::Sequence(sg) = parse(src).expect("parse sequence") else {
            panic!("expected Sequence");
        };
        assert_eq!(sg.participants.len(), 3);
        assert!(sg.participants[0].is_actor);
        assert_eq!(sg.participants[0].label, "用户");
        assert_eq!(sg.rows.len(), 6);
        assert_eq!(sg.groups.len(), 1);
        assert_eq!(sg.groups[0].kind, "alt");
        assert_eq!(sg.groups[0].dividers.len(), 1);
        assert!(!sg.activations.is_empty());
    }

    #[test]
    fn parses_state_diagram_with_start_end_and_composite_states() {
        let src = r#"
stateDiagram-v2
  [*] --> Idle
  state "运行中" as Running {
    [*] --> Fetching
    Fetching --> Parsing : 完成
  }
  Idle --> Running : 启动
  Running --> [*] : 结束
"#;
        let Diagram::State(fg) = parse(src).expect("parse state") else {
            panic!("expected State");
        };
        assert!(fg.nodes.iter().any(|n| n.shape == NodeShape::StartState));
        assert!(fg.nodes.iter().any(|n| n.shape == NodeShape::EndState));
        assert_eq!(fg.subgraphs.len(), 1);
        assert_eq!(fg.subgraphs[0].title, "运行中");
    }

    #[test]
    fn classifies_unsupported_invalid_and_oversized_diagrams() {
        assert_eq!(
            parse("gantt\n  title A"),
            Err(MermaidError::Unsupported("gantt".to_owned()))
        );
        assert_eq!(parse("hello world"), Err(MermaidError::ParseFailed));
        let huge = format!("flowchart TD\n{}", "A --> B\n".repeat(12_000));
        assert_eq!(parse(&huge), Err(MermaidError::TooLarge));
    }
}
