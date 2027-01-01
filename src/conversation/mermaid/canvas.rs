use super::*;

// ============================================================================
// GPUI 自定义绘图 Element：一次测宽，像素级矢量线条、箭头、节点与高亮居中文字
// ============================================================================

#[derive(Clone)]
enum LaidDiagram {
    Flow(LaidFlow),
    Seq(LaidSeq),
}

struct MermaidCanvasElement {
    id: ElementId,
    diagram: Arc<Diagram>,
    scale: f32,
    ui_font: SharedString,
    p: Theme,
}

impl Element for MermaidCanvasElement {
    type RequestLayoutState = LaidDiagram;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let laid = match &*self.diagram {
            Diagram::Flow(fg) | Diagram::State(fg) => {
                LaidDiagram::Flow(layout_flow(fg, self.scale, &self.ui_font, self.p, window))
            }
            Diagram::Sequence(sg) => LaidDiagram::Seq(layout_sequence(
                sg,
                self.scale,
                &self.ui_font,
                self.p,
                window,
            )),
        };
        let sz = match &laid {
            LaidDiagram::Flow(f) => f.size,
            LaidDiagram::Seq(s) => s.size,
        };
        let style = gpui::Style {
            size: gpui::Size {
                width: px(sz.width).into(),
                height: px(sz.height).into(),
            },
            min_size: gpui::Size {
                width: px(sz.width).into(),
                height: px(sz.height).into(),
            },
            ..Default::default()
        };
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, laid)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let ox = f32::from(bounds.origin.x);
        let oy = f32::from(bounds.origin.y);
        match state {
            LaidDiagram::Flow(flow) => paint_flow(flow, ox, oy, self.scale, self.p, window, cx),
            LaidDiagram::Seq(seq) => paint_seq(seq, ox, oy, self.scale, self.p, window, cx),
        }
    }
}

fn paint_shaped_centered(
    blk: &ShapedBlock,
    cx_pos: f32,
    cy_pos: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let top = cy_pos - blk.height * 0.5;
    let lh = px(blk.line_height);
    for (i, line) in blk.lines.iter().enumerate() {
        let w = f32::from(line.width);
        let x = cx_pos - w * 0.5;
        let y = top + (i as f32) * blk.line_height;
        let _ = line.paint(point(px(x), px(y)), lh, TextAlign::Left, None, window, cx);
    }
}

fn paint_arrowhead(
    tip: Point<f32>,
    tail: Point<f32>,
    scale: f32,
    color: gpui::Rgba,
    window: &mut Window,
) {
    let dx = tip.x - tail.x;
    let dy = tip.y - tail.y;
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.5 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let arrow_len = 8.5 * scale;
    let half_w = 4.2 * scale;
    let bx = tip.x - ux * arrow_len;
    let by = tip.y - uy * arrow_len;
    let p1 = point(px(tip.x), px(tip.y));
    let p2 = point(px(bx - uy * half_w), px(by + ux * half_w));
    let p3 = point(px(bx + uy * half_w), px(by - ux * half_w));
    let mut b = PathBuilder::fill();
    b.add_polygon(&[p1, p2, p3], true);
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn paint_flow(
    flow: &LaidFlow,
    ox: f32,
    oy: f32,
    scale: f32,
    p: Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let light = p.light_surface();
    let sg_bg = rgb(mix(p.bg, p.text, if light { 3 } else { 5 }));
    let sg_border = rgb(mix(p.line, p.text, 12));

    // 1. 子图边框与标题
    for sg in &flow.subgraphs {
        let r = Bounds::new(
            point(px(ox + sg.rect.origin.x), px(oy + sg.rect.origin.y)),
            size(px(sg.rect.size.width), px(sg.rect.size.height)),
        );
        window.paint_quad(
            fill(r, sg_bg)
                .corner_radii(px(10. * scale))
                .border_widths(px(1.))
                .border_color(sg_border),
        );
        let title_pos = point(
            px(ox + sg.rect.origin.x + 12. * scale),
            px(oy + sg.rect.origin.y + 7. * scale),
        );
        let _ = sg.title.paint(
            title_pos,
            px(16. * scale),
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }

    // 2. 连线与箭头
    let edge_color = rgba((mix(p.text, p.bg, 38) << 8) | 0xff);
    let edge_thick_color = rgba((mix(p.text, p.bg, 22) << 8) | 0xff);
    let pill_bg = rgb(mix(p.bg, p.text, 4));
    let pill_border = rgba((p.line << 8) | 0x99);

    for edge in &flow.edges {
        if edge.waypoints.len() < 2 {
            continue;
        }
        let stroke_w = match edge.style {
            EdgeStyle::Thick => 2.4 * scale,
            EdgeStyle::Solid | EdgeStyle::Dotted => 1.4 * scale,
        };
        let col = if edge.style == EdgeStyle::Thick {
            edge_thick_color
        } else {
            edge_color
        };
        let mut pb = PathBuilder::stroke(px(stroke_w));
        if edge.style == EdgeStyle::Dotted {
            pb = pb.dash_array(&[px(5. * scale), px(4. * scale)]);
        }
        let first = edge.waypoints[0];
        pb.move_to(point(px(ox + first.x), px(oy + first.y)));
        if edge.is_back && edge.waypoints.len() == 4 {
            let p1 = edge.waypoints[1];
            let p2 = edge.waypoints[2];
            let p3 = edge.waypoints[3];
            pb.cubic_bezier_to(
                point(px(ox + p3.x), px(oy + p3.y)),
                point(px(ox + p1.x), px(oy + p1.y)),
                point(px(ox + p2.x), px(oy + p2.y)),
            );
        } else {
            for pt in &edge.waypoints[1..] {
                pb.line_to(point(px(ox + pt.x), px(oy + pt.y)));
            }
        }
        if let Ok(path) = pb.build() {
            window.paint_path(path, col);
        }

        if matches!(edge.arrow, ArrowKind::Forward | ArrowKind::Both) {
            let n = edge.waypoints.len();
            let tip = edge.waypoints[n - 1];
            let tail = edge.waypoints[n - 2];
            paint_arrowhead(
                point(ox + tip.x, oy + tip.y),
                point(ox + tail.x, oy + tail.y),
                scale,
                col,
                window,
            );
        }
        if edge.arrow == ArrowKind::Both {
            paint_arrowhead(
                point(ox + edge.waypoints[0].x, oy + edge.waypoints[0].y),
                point(ox + edge.waypoints[1].x, oy + edge.waypoints[1].y),
                scale,
                col,
                window,
            );
        }
    }

    // 边文字胶囊绘制在线段之上，避免线条穿过文字。
    for edge in &flow.edges {
        if let Some((pt, lbl)) = &edge.label {
            let pw = lbl.width + 12. * scale;
            let ph = lbl.height + 6. * scale;
            let rect = Bounds::new(
                point(px(ox + pt.x - pw * 0.5), px(oy + pt.y - ph * 0.5)),
                size(px(pw), px(ph)),
            );
            window.paint_quad(
                fill(rect, pill_bg)
                    .corner_radii(px(5. * scale))
                    .border_widths(px(1.))
                    .border_color(pill_border),
            );
            paint_shaped_centered(lbl, ox + pt.x, oy + pt.y, window, cx);
        }
    }

    // 3. 节点形状与文本
    let default_fill = mix(p.panel, p.text, if light { 2 } else { 5 });
    let default_stroke = mix(p.line, p.blue, 24);
    let diamond_fill = mix(p.bg, p.blue, if light { 9 } else { 14 });
    let diamond_stroke = mix(p.blue, p.line, 35);

    for node in &flow.nodes {
        let nx = ox + node.x;
        let ny = oy + node.y;
        let nw = node.w;
        let nh = node.h;
        let ncx = nx + nw * 0.5;
        let ncy = ny + nh * 0.5;

        let fill_hex = node.fill_color.unwrap_or(match node.shape {
            NodeShape::Diamond | NodeShape::Hexagon => diamond_fill,
            _ => default_fill,
        });
        let stroke_hex = node.stroke_color.unwrap_or(match node.shape {
            NodeShape::Diamond | NodeShape::Hexagon => diamond_stroke,
            _ => default_stroke,
        });
        let n_fill = rgb(fill_hex);
        let n_stroke = rgb(stroke_hex);

        match node.shape {
            NodeShape::StartState => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(fill(b, rgb(p.text)).corner_radii(px(nw * 0.5)));
            }
            NodeShape::EndState => {
                let outer = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(outer, rgb(p.bg))
                        .corner_radii(px(nw * 0.5))
                        .border_widths(px(2. * scale))
                        .border_color(rgb(p.text)),
                );
                let inset = 5. * scale;
                let inner = Bounds::new(
                    point(px(nx + inset), px(ny + inset)),
                    size(px((nw - inset * 2.).max(4.)), px((nh - inset * 2.).max(4.))),
                );
                window.paint_quad(fill(inner, rgb(p.text)).corner_radii(px(nw * 0.5)));
            }
            NodeShape::Circle | NodeShape::DoubleCircle => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(nw * 0.5))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
                if node.shape == NodeShape::DoubleCircle {
                    let inset = 4. * scale;
                    let ib = Bounds::new(
                        point(px(nx + inset), px(ny + inset)),
                        size(px((nw - inset * 2.).max(4.)), px((nh - inset * 2.).max(4.))),
                    );
                    window.paint_quad(
                        fill(ib, rgba(0))
                            .corner_radii(px(nw * 0.5))
                            .border_widths(px(1.))
                            .border_color(n_stroke),
                    );
                }
            }
            NodeShape::Diamond => {
                let pts = [
                    point(px(ncx), px(ny)),
                    point(px(nx + nw), px(ncy)),
                    point(px(ncx), px(ny + nh)),
                    point(px(nx), px(ncy)),
                ];
                let mut fb_path = PathBuilder::fill();
                fb_path.add_polygon(&pts, true);
                if let Ok(path) = fb_path.build() {
                    window.paint_path(path, n_fill);
                }
                let mut sb_path = PathBuilder::stroke(px(1.4 * scale));
                sb_path.add_polygon(&pts, true);
                if let Ok(path) = sb_path.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Hexagon => {
                let tip = 12. * scale;
                let pts = [
                    point(px(nx + tip), px(ny)),
                    point(px(nx + nw - tip), px(ny)),
                    point(px(nx + nw), px(ncy)),
                    point(px(nx + nw - tip), px(ny + nh)),
                    point(px(nx + tip), px(ny + nh)),
                    point(px(nx), px(ncy)),
                ];
                let mut fb_path = PathBuilder::fill();
                fb_path.add_polygon(&pts, true);
                if let Ok(path) = fb_path.build() {
                    window.paint_path(path, n_fill);
                }
                let mut sb_path = PathBuilder::stroke(px(1.3 * scale));
                sb_path.add_polygon(&pts, true);
                if let Ok(path) = sb_path.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Parallelogram => {
                let skew = 11. * scale;
                let pts = [
                    point(px(nx + skew), px(ny)),
                    point(px(nx + nw), px(ny)),
                    point(px(nx + nw - skew), px(ny + nh)),
                    point(px(nx), px(ny + nh)),
                ];
                let mut fb_path = PathBuilder::fill();
                fb_path.add_polygon(&pts, true);
                if let Ok(path) = fb_path.build() {
                    window.paint_path(path, n_fill);
                }
                let mut sb_path = PathBuilder::stroke(px(1.3 * scale));
                sb_path.add_polygon(&pts, true);
                if let Ok(path) = sb_path.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Asymmetric => {
                let notch = 10. * scale;
                let pts = [
                    point(px(nx), px(ny)),
                    point(px(nx + nw), px(ny)),
                    point(px(nx + nw), px(ny + nh)),
                    point(px(nx), px(ny + nh)),
                    point(px(nx + notch), px(ncy)),
                ];
                let mut fb_path = PathBuilder::fill();
                fb_path.add_polygon(&pts, true);
                if let Ok(path) = fb_path.build() {
                    window.paint_path(path, n_fill);
                }
                let mut sb_path = PathBuilder::stroke(px(1.3 * scale));
                sb_path.add_polygon(&pts, true);
                if let Ok(path) = sb_path.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Stadium => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(nh * 0.5))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
            }
            NodeShape::Cylinder => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(12. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
                let mut arc = PathBuilder::stroke(px(1.1 * scale));
                arc.move_to(point(px(nx + 2.), px(ny + 8. * scale)));
                arc.cubic_bezier_to(
                    point(px(nx + nw - 2.), px(ny + 8. * scale)),
                    point(px(nx + nw * 0.3), px(ny + 14. * scale)),
                    point(px(nx + nw * 0.7), px(ny + 14. * scale)),
                );
                if let Ok(path) = arc.build() {
                    window.paint_path(path, n_stroke);
                }
            }
            NodeShape::Subroutine => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(6. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
                let off = 7. * scale;
                for lx in [nx + off, nx + nw - off] {
                    window.paint_quad(fill(
                        Bounds::new(point(px(lx), px(ny + 1.)), size(px(1.1), px(nh - 2.))),
                        n_stroke,
                    ));
                }
            }
            NodeShape::Round => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(10. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
            }
            NodeShape::Rect | NodeShape::Bare => {
                let b = Bounds::new(point(px(nx), px(ny)), size(px(nw), px(nh)));
                window.paint_quad(
                    fill(b, n_fill)
                        .corner_radii(px(6. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(n_stroke),
                );
            }
        }

        if !matches!(node.shape, NodeShape::StartState | NodeShape::EndState) {
            paint_shaped_centered(&node.label, ncx, ncy, window, cx);
        }
    }
}

fn paint_actor(cx_pos: f32, top: f32, scale: f32, stroke: gpui::Rgba, window: &mut Window) {
    let head_r = 7. * scale;
    let head_b = Bounds::new(
        point(px(cx_pos - head_r), px(top)),
        size(px(head_r * 2.), px(head_r * 2.)),
    );
    window.paint_quad(
        fill(head_b, rgba(0))
            .corner_radii(px(head_r))
            .border_widths(px(1.5 * scale))
            .border_color(stroke),
    );
    let mut pb = PathBuilder::stroke(px(1.5 * scale));
    let neck_y = top + head_r * 2.;
    let hip_y = neck_y + 13. * scale;
    pb.move_to(point(px(cx_pos), px(neck_y)));
    pb.line_to(point(px(cx_pos), px(hip_y)));
    pb.move_to(point(px(cx_pos - 10. * scale), px(neck_y + 5. * scale)));
    pb.line_to(point(px(cx_pos + 10. * scale), px(neck_y + 5. * scale)));
    pb.move_to(point(px(cx_pos), px(hip_y)));
    pb.line_to(point(px(cx_pos - 8. * scale), px(hip_y + 10. * scale)));
    pb.move_to(point(px(cx_pos), px(hip_y)));
    pb.line_to(point(px(cx_pos + 8. * scale), px(hip_y + 10. * scale)));
    if let Ok(path) = pb.build() {
        window.paint_path(path, stroke);
    }
}

fn paint_seq(
    seq: &LaidSeq,
    ox: f32,
    oy: f32,
    scale: f32,
    p: Theme,
    window: &mut Window,
    cx: &mut App,
) {
    let light = p.light_surface();
    let box_fill = rgb(mix(p.panel, p.text, if light { 3 } else { 6 }));
    let box_border = rgb(mix(p.line, p.blue, 24));
    let line_col = rgba((mix(p.text, p.bg, 45) << 8) | 0xff);
    let msg_col = rgba((mix(p.text, p.bg, 22) << 8) | 0xff);
    let group_bg = rgba((mix(p.bg, p.text, 5) << 8) | 0x44);
    let group_border = rgb(p.line);
    let badge_bg = rgb(mix(p.bg, p.blue, 14));

    // 1. 组合块 (alt / opt / loop / par)
    for g in &seq.groups {
        let r = Bounds::new(
            point(px(ox + g.rect.origin.x), px(oy + g.rect.origin.y)),
            size(px(g.rect.size.width), px(g.rect.size.height)),
        );
        window.paint_quad(
            fill(r, group_bg)
                .corner_radii(px(6. * scale))
                .border_widths(px(1.))
                .border_color(group_border),
        );
        let bw = f32::from(g.badge.width) + 16. * scale;
        let bh = 20. * scale;
        let br = Bounds::new(r.origin, size(px(bw), px(bh)));
        window.paint_quad(
            fill(br, badge_bg)
                .corner_radii(px(4. * scale))
                .border_widths(px(1.))
                .border_color(group_border),
        );
        let _ = g.badge.paint(
            point(r.origin.x + px(8. * scale), r.origin.y + px(3. * scale)),
            px(15. * scale),
            TextAlign::Left,
            None,
            window,
            cx,
        );
        if let Some(lbl) = &g.label {
            let _ = lbl.paint(
                point(
                    r.origin.x + px(bw + 8. * scale),
                    r.origin.y + px(3. * scale),
                ),
                px(15. * scale),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }

    // 2. 生命线（虚线）
    for pp in &seq.participants {
        let mut pb =
            PathBuilder::stroke(px(1.2 * scale)).dash_array(&[px(5. * scale), px(4. * scale)]);
        pb.move_to(point(px(ox + pp.cx), px(oy + seq.lifeline_top)));
        pb.line_to(point(px(ox + pp.cx), px(oy + seq.lifeline_bottom)));
        if let Ok(path) = pb.build() {
            window.paint_path(path, line_col);
        }
    }

    // 3. 激活框
    let act_fill = rgb(mix(p.bg, p.blue, 18));
    let act_border = rgb(mix(p.blue, p.line, 40));
    for act in &seq.activations {
        let r = Bounds::new(
            point(px(ox + act.rect.origin.x), px(oy + act.rect.origin.y)),
            size(px(act.rect.size.width), px(act.rect.size.height)),
        );
        window.paint_quad(
            fill(r, act_fill)
                .corner_radii(px(2.))
                .border_widths(px(1.))
                .border_color(act_border),
        );
    }

    // 3.5 分割线与 [else] 胶囊（画在生命线之上，避免虚线穿字）
    for g in &seq.groups {
        let left_x = px(ox + g.rect.origin.x);
        let right_x = px(ox + g.rect.origin.x + g.rect.size.width);
        for (dy, dl) in &g.dividers {
            let mut pb = PathBuilder::stroke(px(1.)).dash_array(&[px(4. * scale), px(4. * scale)]);
            pb.move_to(point(left_x, px(oy + *dy)));
            pb.line_to(point(right_x, px(oy + *dy)));
            if let Ok(path) = pb.build() {
                window.paint_path(path, group_border);
            }
            if let Some(line) = dl {
                let lx = left_x + px(10. * scale);
                let ly = px(oy + *dy + 3. * scale);
                let pad = px(4. * scale);
                let pill_b = Bounds::new(
                    point(lx - pad, ly - px(1. * scale)),
                    size(line.width + pad * 2., px(17. * scale)),
                );
                window.paint_quad(fill(pill_b, rgb(p.bg)).corner_radii(px(3. * scale)));
                let _ = line.paint(
                    point(lx, ly),
                    px(15. * scale),
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }
    }

    // 4. 参与者头尾框
    for pp in &seq.participants {
        for base_y in [seq.top_y, seq.bottom_y] {
            let x = ox + pp.cx - pp.w * 0.5;
            let y = oy + base_y;
            if pp.is_actor {
                paint_actor(ox + pp.cx, y, scale, box_border.into(), window);
                paint_shaped_centered(
                    &pp.label,
                    ox + pp.cx,
                    y + 42. * scale + pp.label.height * 0.5,
                    window,
                    cx,
                );
            } else {
                let r = Bounds::new(point(px(x), px(y)), size(px(pp.w), px(pp.h)));
                window.paint_quad(
                    fill(r, box_fill)
                        .corner_radii(px(7. * scale))
                        .border_widths(px(1.3 * scale))
                        .border_color(box_border),
                );
                paint_shaped_centered(&pp.label, ox + pp.cx, y + pp.h * 0.5, window, cx);
            }
        }
    }

    // 5. 消息连线与 Note 卡片
    let note_bg = rgb(mix(p.bg, p.accent, if light { 8 } else { 12 }));
    let note_border = rgb(mix(p.accent, p.line, 45));
    for row in &seq.rows {
        match row {
            PlacedSeqRow::Message {
                from_x,
                to_x,
                y,
                self_loop,
                dashed,
                kind,
                label,
            } => {
                let mut pb = PathBuilder::stroke(px(1.4 * scale));
                if *dashed {
                    pb = pb.dash_array(&[px(5. * scale), px(4. * scale)]);
                }
                if *self_loop {
                    let loop_w = 34. * scale;
                    let loop_h = 20. * scale;
                    pb.move_to(point(px(ox + *from_x), px(oy + *y)));
                    pb.line_to(point(px(ox + *from_x + loop_w), px(oy + *y)));
                    pb.line_to(point(px(ox + *from_x + loop_w), px(oy + *y + loop_h)));
                    pb.line_to(point(px(ox + *to_x), px(oy + *y + loop_h)));
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, msg_col);
                    }
                    paint_arrowhead(
                        point(ox + *to_x, oy + *y + loop_h),
                        point(ox + *to_x + 12., oy + *y + loop_h),
                        scale,
                        msg_col,
                        window,
                    );
                    let lx = ox + *from_x + loop_w + 8. * scale + label.width * 0.5;
                    paint_shaped_centered(label, lx, oy + *y + loop_h * 0.5, window, cx);
                } else {
                    pb.move_to(point(px(ox + *from_x), px(oy + *y)));
                    pb.line_to(point(px(ox + *to_x), px(oy + *y)));
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, msg_col);
                    }
                    match kind {
                        SeqArrowKind::Filled => {
                            paint_arrowhead(
                                point(ox + *to_x, oy + *y),
                                point(ox + *from_x, oy + *y),
                                scale,
                                msg_col,
                                window,
                            );
                        }
                        SeqArrowKind::Cross => {
                            let d = 4.5 * scale;
                            let tx = ox + *to_x;
                            let ty = oy + *y;
                            let mut xb = PathBuilder::stroke(px(1.6 * scale));
                            xb.move_to(point(px(tx - d), px(ty - d)));
                            xb.line_to(point(px(tx + d), px(ty + d)));
                            xb.move_to(point(px(tx - d), px(ty + d)));
                            xb.line_to(point(px(tx + d), px(ty - d)));
                            if let Ok(path) = xb.build() {
                                window.paint_path(path, msg_col);
                            }
                        }
                        SeqArrowKind::Open | SeqArrowKind::Async => {
                            let dir = if *to_x >= *from_x { -1. } else { 1. };
                            let tx = ox + *to_x;
                            let ty = oy + *y;
                            let mut ob = PathBuilder::stroke(px(1.4 * scale));
                            ob.move_to(point(px(tx + dir * 8. * scale), px(ty - 4. * scale)));
                            ob.line_to(point(px(tx), px(ty)));
                            if *kind == SeqArrowKind::Open {
                                ob.line_to(point(px(tx + dir * 8. * scale), px(ty + 4. * scale)));
                            }
                            if let Ok(path) = ob.build() {
                                window.paint_path(path, msg_col);
                            }
                        }
                    }
                    let mx = ox + (*from_x + *to_x) * 0.5;
                    let ly = oy + *y - 6. * scale - label.height * 0.5;
                    paint_shaped_centered(label, mx, ly, window, cx);
                }
            }
            PlacedSeqRow::Note { rect, label } => {
                let r = Bounds::new(
                    point(px(ox + rect.origin.x), px(oy + rect.origin.y)),
                    size(px(rect.size.width), px(rect.size.height)),
                );
                window.paint_quad(
                    fill(r, note_bg)
                        .corner_radii(px(6. * scale))
                        .border_widths(px(1.))
                        .border_color(note_border),
                );
                paint_shaped_centered(
                    label,
                    ox + rect.origin.x + rect.size.width * 0.5,
                    oy + rect.origin.y + rect.size.height * 0.5,
                    window,
                    cx,
                );
            }
        }
    }
}

pub(in crate::conversation) fn mermaid_element(
    id: ElementId,
    diagram: Arc<Diagram>,
    scale: f32,
    ui_font: SharedString,
    p: Theme,
) -> AnyElement {
    MermaidCanvasElement {
        id,
        diagram,
        scale: scale.clamp(SCALE_MIN, SCALE_MAX),
        ui_font,
        p,
    }
    .into_any_element()
}
