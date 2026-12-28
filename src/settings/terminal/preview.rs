use super::*;

impl Workspace {
    pub(super) fn terminal_preview(&self, wide: bool, p: Theme, cx: &Context<Self>) -> Div {
        let appearance = &self.prefs.appearance;
        let mut palette = appearance.terminal_palette(self.prefs.light);
        self.preview_custom_color(&mut palette);
        let name = if appearance.terminal.follow {
            appearance
                .general
                .choice(self.prefs.light)
                .name(self.lang())
        } else {
            self.preset_label(appearance.terminal_preset())
        };
        let size = self.prefs.font_size as f32;
        let ansi = palette.ansi;
        let line = |s: &str, c| {
            div()
                .text_size(px(size))
                .text_color(rgb(c))
                .line_height(px(crate::surface::terminal_line_height(size)))
                .flex_none()
                .child(s.to_owned())
        };
        let screen = col()
            .id("term-sample")
            .overflow_scroll()
            .min_h_0()
            .p(px(13.))
            .whitespace_nowrap()
            .font_family(appearance.mono_font().to_owned())
            .when(wide, |el| el.flex_1())
            .when(!wide, |el| el.h(px(200.)))
            .child(
                row()
                    .gap(px(8.))
                    .flex_none()
                    .child(line(r"D:\projects\CLI-Manager", ansi[4]))
                    .child(line("(main)", ansi[5])),
            )
            .child(line("❯ cargo test --locked", palette.foreground))
            .child(line("[INFO] Compiling workspace…", ansi[6]))
            .child(line("[ OK ] Directory ready", ansi[2]))
            .child(line("[WARN] Stale cache", ansi[3]))
            .child(line("[FAIL] Sample error", ansi[1]))
            .child(line("❯ git diff -- src/app.rs", palette.foreground).mt(px(13.)))
            .child(line("@@ -1 +1 @@", ansi[6]))
            .child(line("- let status = \"pending\";", ansi[1]))
            .child(line("+ let status = \"ready\";", ansi[2]))
            .child(
                line(
                    self.t(" 选区预览 / Selection ", " Selection "),
                    palette.foreground,
                )
                .bg(rgb(palette.selection))
                .mt(px(13.))
                .self_start(),
            )
            .child(line("Aa Bb 0123456789 {} [] =>", palette.foreground))
            .child(line("中文 · Terminal", palette.foreground).font_weight(FontWeight::BOLD))
            .child(
                row()
                    .gap(px(7.))
                    .flex_none()
                    .child(line("❯", ansi[2]))
                    .child(div().w(px(1.)).h(px(size)).bg(rgb(palette.cursor))),
            );
        let swatches = div()
            .grid()
            .grid_cols(if wide { 8 } else { 16 })
            .gap(px(4.))
            .flex_none()
            .children(ansi.into_iter().enumerate().map(|(index, color)| {
                div()
                    .id(("ansi-color", index))
                    .bg(rgb(color))
                    .h(px(15.))
                    .rounded_sm()
                    .border_1()
                    .border_color(gpui::rgba(0x88888844))
                    .cursor_pointer()
                    .tooltip(p.tip(format!("ANSI {index} · #{color:06X}")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(format!(
                            "#{color:06X}"
                        )));
                        ui.show(ui.t("颜色值已复制", "Color copied"), cx);
                    }))
            }));
        col()
            .min_h_0()
            .when(wide, |el| el.flex_1())
            .when(!wide, |el| el.flex_none())
            .gap(px(7.))
            .child(
                row()
                    .gap(px(6.))
                    .flex_none()
                    .child(
                        text(name, 13., p.text)
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(text(
                        self.t("仅预览，不执行命令", "Preview only • No commands run"),
                        12.,
                        p.muted,
                    )),
            )
            .child(
                col()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(palette.background))
                    .overflow_hidden()
                    .min_h_0()
                    .when(wide, |el| el.flex_1())
                    .child(
                        row()
                            .px(px(13.))
                            .gap(px(8.))
                            .h(px(35.))
                            .flex_none()
                            .bg(gpui::rgba(0x88888818))
                            .child(icon(TERMINAL, 15., palette.foreground))
                            .child(text("CLI-Manager", 12., palette.foreground).flex_1())
                            .child(
                                text(
                                    self.prefs.tool_label(self.prefs.shell).to_owned(),
                                    12.,
                                    palette.foreground,
                                )
                                .max_w(px(176.))
                                .truncate(),
                            ),
                    )
                    .child(screen)
                    .child(
                        col()
                            .p(px(12.))
                            .gap(px(7.))
                            .flex_none()
                            .border_t_1()
                            .border_color(gpui::rgba(0x88888844))
                            .child(
                                row()
                                    .justify_between()
                                    .child(text(
                                        self.t("ANSI 16 色 · 点击复制", "ANSI 16 · Click to copy"),
                                        12.,
                                        palette.foreground,
                                    ))
                                    .child(text(
                                        format!("{} px", self.prefs.font_size),
                                        12.,
                                        palette.foreground,
                                    )),
                            )
                            .child(swatches),
                    ),
            )
    }
}
