//! Repair only explicit Codex review tables for verified registrations in this Home.
use super::*;
use std::collections::HashSet;

fn header(line: &str) -> Option<String> {
    let table = toml::from_str::<toml::Table>(line).ok()?;
    let (key, value) = table
        .get("hooks")?
        .get("state")?
        .as_table()?
        .iter()
        .next()?;
    value.as_table()?.is_empty().then(|| key.clone())
}

pub(super) fn repair(bytes: &[u8], source: &[u8], exe: &Path, file: &Path) -> Result<Bytes, Issue> {
    let keys = hooks::analyze(
        Tool::Codex,
        exe,
        file,
        source,
        &toml::Table::new(),
        None,
        false,
    )?
    .state_keys;
    let owned: HashSet<_> = keys.into_iter().collect();
    let plain = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = std::str::from_utf8(plain).map_err(|_| Issue::Format)?;
    let lines: Vec<_> = text.split_inclusive('\n').collect();
    // Assign a distinct temporary header to every candidate. A full TOML parse
    // must find a real table at that exact offset (not text inside a string).
    let mut probe = Zeroizing::new(String::new());
    let mut candidates = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[')
            && let Some(key) = header(trimmed)
            && owned.contains(&key)
        {
            let name = format!("cli_manager_review_{i}");
            candidates.push((i, key, name.clone(), probe.len()));
            probe.push_str(&format!("[{name}]\n"));
        } else {
            probe.push_str(line);
        }
    }
    if candidates.len() < 2 {
        return Err(Issue::Format);
    }
    let parsed = toml_edit::Document::parse(probe.as_str()).map_err(|_| Issue::Format)?;
    let mut seen = HashSet::new();
    let mut drop_lines = vec![false; lines.len()];
    for (i, key, name, offset) in candidates.into_iter().rev() {
        let table = parsed
            .get(&name)
            .and_then(|v| v.as_table())
            .ok_or(Issue::Format)?;
        if table.span().is_none_or(|span| span.start != offset)
            || table.is_empty()
            || !table.iter().all(|(k, v)| match k {
                "enabled" => v.is_bool(),
                "trusted_hash" => v.is_str(),
                _ => false,
            })
        {
            return Err(Issue::Format);
        }
        if seen.insert(key) {
            continue;
        }
        drop_lines[i] = true;
        // Only remove simple assignment lines, leaving adjacent comments intact.
        let mut fields = 0;
        for j in i + 1..lines.len() {
            let line = lines[j].trim();
            if line.starts_with('[') {
                break;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if toml::from_str::<toml::Table>(line).is_err() {
                return Err(Issue::Format);
            }
            fields += 1;
            drop_lines[j] = true;
        }
        if fields != table.len() {
            return Err(Issue::Format);
        }
    }
    let mut after = Zeroizing::new(bytes[..bytes.len() - plain.len()].to_vec());
    for (line, skip) in lines.into_iter().zip(drop_lines) {
        if !skip {
            after.extend_from_slice(line.as_bytes());
        }
    }
    toml(&after)?;
    Ok(after)
}

#[test]
fn repair_only_verified_reviews_preserving_last_decision_and_original_bytes() -> anyhow::Result<()>
{
    use std::fs;
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("hooks.json");
    let config = dir.path().join("config.toml");
    let plan = || Plan::prepare(Tool::Codex, dir.path().to_owned(), None, None, false);
    let hooks = plan().unwrap().1.changes.remove(0).after;
    fs::write(&file, &hooks)?;
    let key = format!("{}:stop:0:0", file.display());
    let prefix = "\u{feff}[features]\r\nhooks=false\r\n";
    let first = format!(
        "[hooks.state.{}]\r\ntrusted_hash='old'\r\n",
        serde_json::to_string(&key)?
    );
    let last = format!("# kept\r\n[hooks.state.'{key}']\r\nenabled=false\r\n[other]\r\nx=42\r\n");
    let original = format!("{prefix}{first}{last}");
    fs::write(&config, &original)?;
    let (report, stale) = plan().unwrap();
    assert!(report.duplicates && !report.trusted && stale.changes.len() == 1);
    assert_eq!(fs::read_to_string(&config)?, original);
    fs::write(&file, b"{}")?;
    assert_eq!(stale.apply(), Err(Issue::Changed));
    assert!(plan().is_err());
    fs::write(&file, &hooks)?;
    let stale = plan().unwrap().1;
    fs::write(&config, "# changed")?;
    assert_eq!(stale.apply(), Err(Issue::Changed));
    for invalid in [
        format!("{first}{last}[other]\nx=3"),
        format!("{first}unknown=42\n{last}"),
        format!("note=\"\"\"\n{first}\"\"\"\n{first}{last}"),
        original.replace("stop:0:0", "stop:1:0"),
        format!("{first}{last}broken="),
    ] {
        fs::write(&config, &invalid)?;
        assert!(plan().is_err());
        assert_eq!(fs::read_to_string(&config)?, invalid);
    }
    fs::write(&config, &original)?;
    plan().unwrap().1.apply().unwrap();
    assert_eq!(fs::read_to_string(&config)?, format!("{prefix}{last}"));
    assert_eq!(fs::read(&file)?, *hooks);
    let backup = fs::read_dir(dir.path())?
        .flatten()
        .find(|e| e.path().extension().is_some_and(|s| s == "bak"))
        .unwrap();
    assert_eq!(fs::read_to_string(backup.path())?, original);
    assert!(!plan().unwrap().0.duplicates);
    Ok(())
}
