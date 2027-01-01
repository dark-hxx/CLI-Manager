use super::*;

// ============================================================================
// 文件引用智能识别与同名自动消歧
// ============================================================================

struct CitationEdit {
    range: Range<usize>,
    inner_style_range: Range<usize>,
    label: String,
    target: LinkTarget,
    /// 若原本是带灰底的行内代码胶囊，重写时须从 `code_pills` / `code_runs` 移除。
    from_code_span: bool,
}

fn visit_rich_texts(blocks: &[Block], f: &mut impl FnMut(&RichText)) {
    for block in blocks {
        match &block.kind {
            BlockKind::Paragraph | BlockKind::Heading(_) => f(&block.rich),
            BlockKind::TableHead | BlockKind::TableRow => {
                for cell in &block.cells {
                    f(cell);
                }
            }
            BlockKind::Callout { body, .. } => visit_rich_texts(body, f),
            BlockKind::Details { summary, body, .. } => {
                f(summary);
                visit_rich_texts(body, f);
            }
            BlockKind::Code { .. } | BlockKind::DisplayMath { .. } | BlockKind::Rule => {}
        }
    }
}

fn visit_rich_texts_mut(blocks: &mut [Block], f: &mut impl FnMut(&mut RichText)) {
    for block in blocks {
        match &mut block.kind {
            BlockKind::Paragraph | BlockKind::Heading(_) => f(&mut block.rich),
            BlockKind::TableHead | BlockKind::TableRow => {
                for cell in &mut block.cells {
                    f(cell);
                }
            }
            BlockKind::Callout { body, .. } => visit_rich_texts_mut(body, f),
            BlockKind::Details { summary, body, .. } => {
                f(summary);
                visit_rich_texts_mut(body, f);
            }
            BlockKind::Code { .. } | BlockKind::DisplayMath { .. } | BlockKind::Rule => {}
        }
    }
}

fn normalize_key_rel(raw: &str, index: Option<&FileIndex>) -> (String, bool) {
    if let Some(idx) = index
        && let Some(resolved) = idx.resolve(raw, false)
    {
        return (resolved.rel, resolved.is_dir);
    }
    let mut norm = raw.replace('\\', "/");
    while let Some(rest) = norm.strip_prefix("./") {
        norm = rest.to_owned();
    }
    let is_dir = norm.ends_with('/');
    (norm.trim_end_matches('/').to_owned(), is_dir)
}

fn link_label_mode(label: &str, rel: &str, is_dir: bool) -> (bool, bool) {
    // 返回 (是否应按文件引用重排显示, 原标签是否已自带行号或完整目录需要显示行号)。
    let trimmed = label.trim().trim_matches('`');
    if trimmed.is_empty() {
        return (false, false);
    }
    let (path_only, has_line) = if let Some((p, _)) = trimmed.split_once("#L") {
        (p, true)
    } else if let Some((p, _)) = trimmed.split_once("#l") {
        (p, true)
    } else {
        let skip = if is_windows_drive_path(trimmed) { 2 } else { 0 };
        if let Some(col) = trimmed[skip..].find(':').map(|i| i + skip)
            && trimmed[col + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        {
            (&trimmed[..col], true)
        } else {
            (trimmed, false)
        }
    };
    let mut norm = path_only.replace('\\', "/");
    while let Some(rest) = norm.strip_prefix("./") {
        norm = rest.to_owned();
    }
    let norm = norm.trim_end_matches('/');
    let rel_norm = rel.trim_end_matches('/');
    if is_dir {
        let matches_dir = norm.eq_ignore_ascii_case(rel_norm)
            || (norm.contains('/')
                && rel_norm
                    .to_ascii_lowercase()
                    .ends_with(&format!("/{}", norm.to_ascii_lowercase())));
        return (matches_dir, has_line);
    }
    let leaf = rel_norm.rsplit('/').next().unwrap_or(rel_norm);
    if norm.eq_ignore_ascii_case(rel_norm)
        || (norm.contains('/')
            && rel_norm
                .to_ascii_lowercase()
                .ends_with(&format!("/{}", norm.to_ascii_lowercase())))
    {
        return (true, has_line);
    }
    if norm.eq_ignore_ascii_case(leaf) {
        // 原链接已是短文件名：只有同名冲突或自带行号时才重排。
        return (true, has_line);
    }
    (false, false)
}

fn find_plain_file_candidates(
    rich: &RichText,
    index: &FileIndex,
) -> Vec<(Range<usize>, file_index::ResolvedFileRef)> {
    static PLAIN_PATH_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r#"(?:[A-Za-z]:[\\/]|(?:\.{1,2}[\\/])|[A-Za-z0-9_.\-@]+(?:[\\/][A-Za-z0-9_.\-@]+)+)[\\/]*(?:#[Ll]\d+(?:-[Ll]?\d+)?|:\d+(?:[:\-]\d+)*|\(\d+(?:,\d+)?\))?"#,
        )
        .expect("plain file path pattern is valid")
    });

    let mut excluded: Vec<Range<usize>> = Vec::new();
    for l in &rich.links {
        excluded.push(l.range.clone());
    }
    for p in &rich.code_pills {
        excluded.push(p.clone());
    }
    for p in &rich.kbd_pills {
        excluded.push(p.clone());
    }
    for f in &rich.formulas {
        excluded.push(f.range.clone());
    }
    for s in &rich.scripts {
        excluded.push(s.range.clone());
    }

    let overlaps_excluded =
        |r: &Range<usize>| -> bool { excluded.iter().any(|e| e.start < r.end && r.start < e.end) };

    let text = rich.display.as_str();
    let mut out = Vec::new();
    for m in PLAIN_PATH_RE.find_iter(text) {
        let mut r = m.start()..m.end();
        let before = text[..r.start].chars().next_back();
        if before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '@' | ':' | '/')) {
            continue;
        }
        // 剥离尾部常见标点。
        while r.end > r.start {
            let sub = &text[r.clone()];
            let Some(last) = sub.chars().next_back() else {
                break;
            };
            let drop = match last {
                '.' | ',' | ';' | ':' | '!' | '?' => true,
                ')' => {
                    let extra = sub
                        .matches(')')
                        .count()
                        .saturating_sub(sub.matches('(').count());
                    extra > 0
                }
                _ => false,
            };
            if drop {
                r.end -= last.len_utf8();
            } else {
                break;
            }
        }
        if r.start >= r.end || overlaps_excluded(&r) {
            continue;
        }
        let after = text[r.end..].chars().next();
        if after.is_some_and(|c| c.is_alphanumeric() || matches!(c, '/' | '\\')) {
            continue;
        }
        let cand = &text[r.clone()];
        if let Some(resolved) = index.resolve(cand, false) {
            out.push((r, resolved));
        }
    }
    out
}

fn register_basename(basename_paths: &mut HashMap<String, Vec<String>>, rel: &str, is_dir: bool) {
    if is_dir {
        return;
    }
    let leaf = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    let list = basename_paths.entry(leaf).or_default();
    if !list
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(rel))
    {
        list.push(rel.to_owned());
    }
}

fn collect_edits_for_rich(
    rich: &RichText,
    index: Option<&FileIndex>,
    basename_paths: &HashMap<String, Vec<String>>,
) -> Vec<CitationEdit> {
    let mut edits = Vec::new();
    for link in &rich.links {
        let LinkTarget::File {
            raw,
            icon_name,
            line,
            is_dir,
        } = &link.target
        else {
            continue;
        };
        let label_start = link
            .icon_prefix
            .as_ref()
            .map_or(link.range.start, |p| p.end);
        let label = &rich.display[label_start..link.range.end];
        let (norm_rel, resolved_dir) = normalize_key_rel(raw, index);
        let is_dir_final = *is_dir || resolved_dir;
        let (rewrite, keep_line) = link_label_mode(label, &norm_rel, is_dir_final);
        if !rewrite {
            continue;
        }
        let shown_line = if keep_line { *line } else { None };
        let new_label =
            file_index::short_display_label(&norm_rel, is_dir_final, shown_line, basename_paths);
        if new_label == label && is_dir_final == *is_dir {
            continue;
        }
        edits.push(CitationEdit {
            range: link.range.clone(),
            inner_style_range: label_start..link.range.end,
            label: new_label,
            target: LinkTarget::File {
                raw: raw.clone(),
                icon_name: icon_name.clone(),
                line: *line,
                is_dir: is_dir_final,
            },
            from_code_span: false,
        });
    }

    if let Some(idx) = index {
        for cs in &rich.code_spans {
            let raw_code = &rich.display[cs.code.clone()];
            if let Some(resolved) = idx.resolve(raw_code, true) {
                let label = file_index::short_display_label(
                    &resolved.rel,
                    resolved.is_dir,
                    resolved.line,
                    basename_paths,
                );
                edits.push(CitationEdit {
                    range: cs.pill.clone(),
                    inner_style_range: cs.code.clone(),
                    label,
                    target: LinkTarget::File {
                        raw: resolved.abs.to_string_lossy().into_owned(),
                        icon_name: resolved.icon_name,
                        line: resolved.line,
                        is_dir: resolved.is_dir,
                    },
                    from_code_span: true,
                });
            }
        }
        for (range, resolved) in find_plain_file_candidates(rich, idx) {
            let label = file_index::short_display_label(
                &resolved.rel,
                resolved.is_dir,
                resolved.line,
                basename_paths,
            );
            edits.push(CitationEdit {
                range: range.clone(),
                inner_style_range: range,
                label,
                target: LinkTarget::File {
                    raw: resolved.abs.to_string_lossy().into_owned(),
                    icon_name: resolved.icon_name,
                    line: resolved.line,
                    is_dir: resolved.is_dir,
                },
                from_code_span: false,
            });
        }
    }

    edits.sort_by_key(|e| (e.range.start, e.range.end));
    // 剔除任何意外重叠。
    let mut non_overlapping: Vec<CitationEdit> = Vec::with_capacity(edits.len());
    for edit in edits {
        if non_overlapping
            .last()
            .is_some_and(|prev| edit.range.start < prev.range.end)
        {
            continue;
        }
        non_overlapping.push(edit);
    }
    non_overlapping
}

fn apply_citation_edits(rich: &RichText, edits: &[CitationEdit]) -> RichText {
    if edits.is_empty() {
        return rich.clone();
    }
    let mut out = RichText::default();
    // 分段映射：[old_start..old_end) 对应未修改片段的 delta，便于重算 formulas / scripts / links 偏移。
    let mut unchanged_segments: Vec<(Range<usize>, usize)> = Vec::new();
    let mut replaced_ranges: Vec<Range<usize>> = Vec::with_capacity(edits.len());
    let mut replaced_links: Vec<Range<usize>> = Vec::new();
    let mut cursor = 0usize;

    for edit in edits {
        let s = edit.range.start.min(rich.display.len());
        let e = edit.range.end.min(rich.display.len());
        if cursor < s {
            let new_start = out.display.len();
            out.display.push_str(&rich.display[cursor..s]);
            unchanged_segments.push((cursor..s, new_start));
        }

        // 继承外部语义样式（加粗、斜体、删除线）。
        let mut style = SpanStyle::default();
        for (sr, st) in &rich.spans {
            if sr.start < edit.inner_style_range.end && edit.inner_style_range.start < sr.end {
                style.bold |= st.bold;
                style.italic |= st.italic;
                style.strike |= st.strike;
            }
        }
        style.link = true;
        style.file_link = true;

        let link_start = out.display.len();
        let icon_prefix = out.push_skip(ICON_PAD);
        out.push(&edit.label, style);
        let link_end = out.display.len();
        out.links.push(LinkSpan {
            range: link_start..link_end,
            icon_prefix: Some(icon_prefix),
            target: edit.target.clone(),
        });

        replaced_ranges.push(s..e);
        if !edit.from_code_span {
            replaced_links.push(s..e);
        }
        cursor = e;
    }
    if cursor < rich.display.len() {
        let new_start = out.display.len();
        out.display.push_str(&rich.display[cursor..]);
        unchanged_segments.push((cursor..rich.display.len(), new_start));
    }

    let map_unchanged = |old_range: &Range<usize>| -> Option<Range<usize>> {
        if replaced_ranges
            .iter()
            .any(|rr| rr.start < old_range.end && old_range.start < rr.end)
        {
            return None;
        }
        let seg = unchanged_segments
            .iter()
            .find(|(seg_r, _)| seg_r.start <= old_range.start && old_range.end <= seg_r.end)?;
        let off = seg.1;
        Some((off + (old_range.start - seg.0.start))..(off + (old_range.end - seg.0.start)))
    };

    for (seg_r, new_start) in &unchanged_segments {
        for (sr, st) in &rich.spans {
            let s = sr.start.max(seg_r.start);
            let e = sr.end.min(seg_r.end);
            if s < e {
                let ns = *new_start + (s - seg_r.start);
                let ne = *new_start + (e - seg_r.start);
                out.spans.push((ns..ne, *st));
            }
        }
    }

    for pill in &rich.code_pills {
        if let Some(nr) = map_unchanged(pill) {
            out.code_pills.push(nr);
        }
    }
    for pill in &rich.kbd_pills {
        if let Some(nr) = map_unchanged(pill) {
            out.kbd_pills.push(nr);
        }
    }
    for cr in &rich.code_runs {
        if let Some(nr) = map_unchanged(cr) {
            out.code_runs.push(nr);
        }
    }
    for cs in &rich.code_spans {
        if let (Some(np), Some(nc)) = (map_unchanged(&cs.pill), map_unchanged(&cs.code)) {
            out.code_spans.push(CodeSpan {
                pill: np,
                code: nc,
                style: cs.style,
            });
        }
    }
    for skip in &rich.skip_copy {
        if let Some(nr) = map_unchanged(skip) {
            out.skip_copy.push(nr);
        }
    }
    for link in &rich.links {
        if replaced_links.contains(&link.range) {
            continue;
        }
        if let Some(nr) = map_unchanged(&link.range) {
            let icon_prefix = link.icon_prefix.as_ref().and_then(|p| map_unchanged(p));
            out.links.push(LinkSpan {
                range: nr,
                icon_prefix,
                target: link.target.clone(),
            });
        }
    }
    for f in &rich.formulas {
        if let Some(nr) = map_unchanged(&f.range) {
            out.formulas.push(FormulaSpan {
                range: nr,
                source: f.source.clone(),
            });
        }
    }
    for s in &rich.scripts {
        if let Some(nr) = map_unchanged(&s.range) {
            out.scripts.push(ScriptSpan {
                range: nr,
                text: s.text.clone(),
                sup: s.sup,
            });
        }
    }

    out.spans.sort_by_key(|(r, _)| (r.start, r.end));
    out.links.sort_by_key(|l| l.range.start);
    out.skip_copy.sort_by_key(|r| r.start);
    out
}

/// 将一条回复内命中工作区文件的行内代码/纯文本路径/原始路径链接升级为 AGY 风格的文件图标短引用。
pub(in crate::conversation) fn resolve_blocks_for_index(
    blocks: &[Block],
    index: Option<&FileIndex>,
) -> Arc<Vec<Block>> {
    let mut basename_paths: HashMap<String, Vec<String>> = HashMap::new();
    visit_rich_texts(blocks, &mut |rich| {
        for link in &rich.links {
            if let LinkTarget::File { raw, is_dir, .. } = &link.target {
                let label_start = link
                    .icon_prefix
                    .as_ref()
                    .map_or(link.range.start, |p| p.end);
                let label = &rich.display[label_start..link.range.end];
                let (norm_rel, resolved_dir) = normalize_key_rel(raw, index);
                let (rewrite, _) = link_label_mode(label, &norm_rel, *is_dir || resolved_dir);
                if rewrite {
                    register_basename(&mut basename_paths, &norm_rel, *is_dir || resolved_dir);
                }
            }
        }
        if let Some(idx) = index {
            for cs in &rich.code_spans {
                if let Some(res) = idx.resolve(&rich.display[cs.code.clone()], true) {
                    register_basename(&mut basename_paths, &res.rel, res.is_dir);
                }
            }
            for (_, res) in find_plain_file_candidates(rich, idx) {
                register_basename(&mut basename_paths, &res.rel, res.is_dir);
            }
        }
    });

    if basename_paths.is_empty() && index.is_none() {
        return Arc::new(blocks.to_vec());
    }

    let mut out = blocks.to_vec();
    visit_rich_texts_mut(&mut out, &mut |rich| {
        let edits = collect_edits_for_rich(rich, index, &basename_paths);
        if !edits.is_empty() {
            *rich = apply_citation_edits(rich, &edits);
        }
    });
    Arc::new(out)
}
