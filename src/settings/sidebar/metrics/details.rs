use super::*;

fn meter(value: u64, segments: u64, p: Theme) -> Div {
    let count = (value.min(100) * segments).div_ceil(100);
    row()
        .min_w_0()
        .flex_1()
        .gap(px(2.))
        .children((0..segments).map(|i| {
            let color = match i {
                n if n >= count => p.line,
                n if n * 100 < segments * 60 => p.green,
                n if n * 100 < segments * 82 => mix(0xffbf32, p.text, 20),
                _ => p.red,
            };
            gpui::div()
                .flex_1()
                .h(px(8.))
                .rounded(px(1.))
                .bg(rgb(color))
        }))
}

impl Workspace {
    pub(super) fn thread_details(
        &self,
        body: Div,
        threads: &[u8],
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        if threads.is_empty() {
            return body;
        }
        let expanded = self.preferences.threads_expanded;
        let ready = self.preferences.stats.cpu.is_some();
        body.child(
            row()
                .id("resource-threads")
                .cursor_pointer()
                .rounded_md()
                .p(px(4.))
                .hover(|e| e.bg(rgb(p.hover)))
                .child(
                    text(
                        format!("{} {}", threads.len(), self.t("线程", "threads")),
                        11.,
                        p.sub,
                    )
                    .flex_1(),
                )
                .child(text(
                    if expanded {
                        self.t("收起  −", "Hide  −")
                    } else {
                        self.t("展开  +", "Show  +")
                    },
                    11.,
                    p.accent,
                ))
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.preferences.threads_expanded = !ui.preferences.threads_expanded;
                    cx.notify();
                })),
        )
        .when(expanded, |e| {
            let label_width = px(if threads.len() > 99 { 30. } else { 24. });
            e.child(
                gpui::div()
                    .grid()
                    .grid_cols(2)
                    .gap_x(px(14.))
                    .gap_y(px(6.))
                    .children(threads.iter().enumerate().map(|(i, &v)| {
                        row()
                            .min_w_0()
                            .gap(px(4.))
                            .child(
                                text(format!("#{}", i + 1), 11., p.muted)
                                    .w(label_width)
                                    .flex_none(),
                            )
                            .child(meter(v.into(), 8, p))
                            .child(
                                text(
                                    if ready { format!("{v}%") } else { "—".into() },
                                    11.,
                                    p.text,
                                )
                                .w(px(32.))
                                .flex_none()
                                .text_right(),
                            )
                    })),
            )
        })
    }

    pub(super) fn gpu_details(&self, body: Div, p: Theme) -> Div {
        let stats = self.preferences.stats;
        let body = if let Some(v) = stats.gpu {
            let values: Vec<_> = self
                .preferences
                .samples
                .iter()
                .filter_map(|s| s.gpu)
                .collect();
            let peak = values.iter().copied().max().unwrap_or(v);
            let avg = values.iter().sum::<u64>() as f64 / values.len().max(1) as f64;
            let (label, color) = match v {
                86..=u64::MAX => (self.t("极高", "Critical"), p.red),
                62..=85 => (self.t("较高", "High"), mix(0xffbf32, p.text, 20)),
                25..=61 => (self.t("正常", "Normal"), p.accent),
                _ => (self.t("低", "Low"), p.green),
            };
            body.child(field(
                self.t("GPU 负载", "GPU load"),
                label.into(),
                color,
                p,
            ))
            .child(plot(
                vec![(
                    values.into_iter().map(Some).collect(),
                    mix(0xbc70ff, p.text, 20),
                )],
                100,
                p,
                PlotStyle::Resource,
            ))
            .child(
                row()
                    .gap(px(6.))
                    .child(tile(
                        self.t("平均", "Average"),
                        format!("{avg:.1}%"),
                        p.accent,
                        p,
                    ))
                    .child(tile(self.t("峰值", "Peak"), format!("{peak}%"), color, p)),
            )
            .child(row().child(meter(v, 18, p)))
        } else {
            body.child(text(
                self.t("GPU 使用率暂不可用", "GPU usage unavailable"),
                11.,
                p.muted,
            ))
        };
        body.when_some(stats.vram, |e, n| {
            // Never show usage above capacity if a driver reports inconsistent figures.
            let (label, value) = match stats.vram_total.filter(|total| *total >= n) {
                Some(total) => (self.labels()[23], used_of(n, total)),
                None => (self.t("已用显存", "Video memory used"), bytes(n)),
            };
            e.child(field(label, value, p.text, p))
        })
    }

    pub(super) fn process_details(&self, body: Div, p: Theme) -> Div {
        let rows = &self.preferences.top_processes;
        let line = |cpu: String, mem: String, name: Div, pid: String, color| {
            row()
                .gap(px(3.))
                .min_w_0()
                .child(text(cpu, 10., color).w(px(42.)).flex_none())
                .child(text(mem, 10., color).w(px(34.)).flex_none())
                .child(name.flex_1().min_w_0().overflow_hidden())
                .child(text(pid, 10., color).w(px(41.)).text_right().flex_none())
        };
        body.child(text(
            self.t("CPU 前五 · 单核 100%", "Top 5 · 100% per core"),
            11.,
            p.muted,
        ))
        .child(line(
            "CPU".into(),
            self.t("内存", "RAM").into(),
            text(self.t("软件", "App"), 10., p.muted),
            "PID".into(),
            p.muted,
        ))
        .when(rows.is_empty(), |e| {
            e.child(text(
                self.t("暂无进程数据", "No process data"),
                11.,
                p.muted,
            ))
        })
        .children(rows.iter().map(|item| {
            let name = row()
                .gap(px(4.))
                .when_some(item.icon.as_ref(), |e, data| {
                    e.child(
                        gpui::img(std::sync::Arc::new(gpui::Image::from_bytes(
                            gpui::ImageFormat::Bmp,
                            data.to_vec(),
                        )))
                        .size(px(15.))
                        .flex_none(),
                    )
                })
                .when(item.icon.is_none(), |e| {
                    e.child(p.status(symbols::LAYERS, 14., p.muted))
                })
                .child(text(item.name.clone(), 11., p.text).truncate().min_w_0());
            let tooltip = format!("{} · {} MiB\n{}", item.name, item.mib, item.command);
            line(
                percent(item.cpu),
                item.memory.map(percent).unwrap_or_else(|| "—".into()),
                name,
                item.pid.to_string(),
                p.text,
            )
            .id(("resource-process", item.pid as usize))
            .tooltip(p.tip(tooltip))
            .border_t_1()
            .border_color(rgb(p.line))
            .pt(px(5.))
        }))
    }
}

fn percent(n: f32) -> String {
    if n >= 10. {
        format!("{n:.0}%")
    } else {
        format!("{n:.1}%")
    }
}

/// The unit is written once when both sides share it.
fn used_of(used: u64, total: u64) -> String {
    let (used, total) = (bytes(used), bytes(total));
    match (used.split_once(' '), total.split_once(' ')) {
        (Some((n, a)), Some((_, b))) if a == b => format!("{n} / {total}"),
        _ => format!("{used} / {total}"),
    }
}

#[test]
fn shared_unit_is_written_once() {
    assert_eq!(used_of(4_553_871_360, 11_646_533_632), "4.2 / 11 GB");
    assert_eq!(used_of(512 << 20, 11 << 30), "512 MB / 11 GB");
}
