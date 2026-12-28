//! Recognize whole historical templates, never launch commands read from user files.
use super::*;
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeSet};

/// Decides whether a registration belongs to CLI-Manager. Registrations made by another
/// installation are accepted only after the user asked to take them over.
pub(super) struct Owner<'a> {
    pub exe: &'a str,
    pub takeover: bool,
    others: RefCell<BTreeSet<String>>,
}
impl<'a> Owner<'a> {
    pub fn new(exe: &'a str, takeover: bool) -> Self {
        Self {
            exe,
            takeover,
            others: RefCell::default(),
        }
    }
    pub fn verify(&self, cmd: &str, exact: impl Fn(&str) -> bool) -> bool {
        hook_compat::verified_command(self.exe, cmd, &exact)
            || registered_program(cmd)
                .is_some_and(|program| exact(&program) && self.accept(&program))
    }
    pub fn accept(&self, program: &str) -> bool {
        let ok = self.takeover && another_installation(program);
        if ok {
            self.others.borrow_mut().insert(program.replace('\\', "/"));
        }
        ok
    }
    pub fn others(self) -> Vec<String> {
        self.others.into_inner().into_iter().collect()
    }
}

// Absolute path to one of our two executable names. Never probed or launched.
fn another_installation(program: &str) -> bool {
    let raw = program.as_bytes();
    let drive = raw.len() > 3
        && raw[0].is_ascii_alphabetic()
        && raw[1] == b':'
        && matches!(raw[2], b'/' | b'\\');
    (drive || raw.first() == Some(&b'/') && raw.get(1) != Some(&b'/'))
        && raw.len() <= 4096
        && !program.chars().any(char::is_control)
        && program.rsplit(['/', '\\']).next().is_some_and(|name| {
            ["cli-manager", "cli-manager.exe", "fardock.exe"]
                .iter()
                .any(|v| name.eq_ignore_ascii_case(v))
        })
}

// Extract a candidate only. Callers regenerate the entire template from it and compare.
fn registered_program(cmd: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    if let Some((_, script)) = cmd.split_once(" -EncodedCommand ") {
        let units = STANDARD
            .decode(script)
            .ok()?
            .chunks(2)
            .map(|v| Some(u16::from_le_bytes(v.try_into().ok()?)))
            .collect::<Option<Vec<_>>>()?;
        let script = String::from_utf16(&units).ok()?;
        let path = script
            .split_once("FromBase64String('")?
            .1
            .split_once("')")?
            .0;
        return String::from_utf8(STANDARD.decode(path).ok()?).ok();
    }
    let (program, _) = cmd
        .split_once(" --subagent-hook ")
        .or_else(|| cmd.split_once(" __hook --source "))?;
    let quoted = |s: &str, mark: char| Some(s.strip_prefix(mark)?.strip_suffix(mark)?.to_owned());
    if let Some((_, path)) = program.split_once(" -Command \"& ") {
        return Some(quoted(path, '\'')?.replace("''", "'"));
    }
    quoted(program, '"')
        .or_else(|| Some(quoted(program, '\'')?.replace("'\\''", "'")))
        .or_else(|| Some(program.to_owned()))
}

pub(super) fn grok_match(entry: &Value, owner: &Owner, event: &str, matcher: &str) -> bool {
    let Some(cmd) = entry["hooks"][0]["command"].as_str() else {
        return false;
    };
    owner.verify(cmd, |program| {
        let mut wanted = grok_handler(program, event, matcher);
        if *entry == wanted {
            return true;
        }
        wanted["hooks"][0]["timeout"] = json!(5);
        if *entry == wanted {
            return true;
        }
        let cmd = hook_compat::original_command(program, "grok", event);
        *entry == json!({"matcher":matcher,"hooks":[{"type":"command","command":cmd,"timeout":15}]})
    })
}

pub(super) fn agy_handler(
    exe: &str,
    event: &str,
    original: bool,
    distro: Option<&str>,
) -> Option<Value> {
    let args = if original {
        format!("__hook --source antigravity --event {event}")
    } else {
        format!("--subagent-hook agy {event}")
    };
    let mut command = if exe.starts_with('/') {
        format!("'{}' {args}", exe.replace('\'', "'\\''"))
    } else if cfg!(windows) && exe.as_bytes().get(1) == Some(&b':') {
        agy_windows(&exe.replace('/', "\\"), &args)?
    } else {
        format!("\"{exe}\" {args}")
    };
    if let Some(name) = distro {
        if !crate::settings::native::wsl::valid(name) || !exe.starts_with('/') {
            return None;
        }
        command.push_str(&format!(" --agy-wsl-distro '{name}'"));
    }
    Some(json!([{"type":"command","command":command,"timeout":10}]))
}

// Older agy launchers split quoted paths. Pass only fixed arguments and encode
// the installation path as data, without PowerShell interpolating the path.
fn agy_windows(path: &str, args: &str) -> Option<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let simple = |s: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"\\:._-".contains(&b))
    };
    if simple(path) {
        return Some(format!("{path} {args}"));
    }
    let shell = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let ps = shell.to_str()?;
    if !shell.is_absolute() || !simple(ps) || !shell.is_file() {
        return None;
    }
    let script = format!(
        "$ProgressPreference='SilentlyContinue';$ErrorActionPreference='Stop';$s=[Diagnostics.ProcessStartInfo]::new();$s.UseShellExecute=$false;$s.FileName=[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'));$s.Arguments='{args}';$p=[Diagnostics.Process]::Start($s);$p.WaitForExit();exit $p.ExitCode",
        STANDARD.encode(path.as_bytes())
    );
    let cmd = format!(
        "{ps} -NoLogo -NoProfile -NonInteractive -EncodedCommand {}",
        STANDARD.encode(
            script
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        )
    );
    (cmd.len() <= 8191).then_some(cmd)
}

// Only exact released Pi templates are writable. Normalize the generated fields,
// not arbitrary TypeScript. A marker or executable substring alone is not enough.
pub(super) fn pi_template(text: &str) -> Option<(u8, Option<String>, bool)> {
    if text.starts_with("// __CLI_MANAGER_PI_HOOK__\n") {
        let (body, footer) = text.split_once("// CLI_MANAGER_MODULE:")?;
        let mut normalized = body.to_owned();
        let mut mask = 0;
        let mut marked = 0;
        for (index, (field, token)) in [
            ("sessionStart", "__SESSION_START__"),
            ("running", "__RUNNING__"),
            ("stop", "__STOP__"),
        ]
        .into_iter()
        .enumerate()
        {
            let flag = 1 << index;
            let enabled = normalized.contains(&format!("  {field}: true,"));
            if enabled {
                mask |= flag;
            }
            normalized = normalized.replacen(
                &format!("  {field}: {enabled},"),
                &format!("  {field}: {token},"),
                1,
            );
        }
        for (idx, line) in footer.lines().enumerate() {
            let key = if idx == 0 {
                line
            } else {
                line.strip_prefix("// CLI_MANAGER_MODULE:")?
            };
            let flag = match key {
                "sessionStart" => 1,
                "running" => 2,
                "stop" => 4,
                _ => return None,
            };
            if marked & flag != 0 {
                return None;
            }
            marked |= flag;
        }
        return (mask != 0
            && mask == marked
            && format!("{:x}", Sha256::digest(normalized.as_bytes()))
                == "e7b5e3539d002555fee6e8c180d1eef7ea40d8929fe2b1819637fbcd27ee403f")
            .then_some((mask, None, true));
    }
    let after = text
        .split_once("spawn(")
        .or_else(|| text.split_once("spawnSync("))?
        .1;
    let mut values = serde_json::Deserializer::from_str(after).into_iter::<String>();
    let path = values.next()?.ok()?;
    let literal = serde_json::to_string(&path).ok()?;
    let source = text.replacen(&literal, "__BINARY__", 1);
    if source == include_str!("../pi_legacy.ts").replace("\r\n", "\n") {
        return Some((7, Some(path), true));
    }
    let mask = source
        .split_once("const enabled = ")?
        .1
        .split_once(';')?
        .0
        .parse::<u8>()
        .ok()?;
    if !(1..=7).contains(&mask) {
        return None;
    }
    let normalized = source.replacen(
        &format!("const enabled = {mask};"),
        "const enabled = __MASK__;",
        1,
    );
    let old = format!("{:x}", Sha256::digest(normalized.as_bytes()))
        == "4ea556d0f183026170c7bc3e3b0139c50df85e97b8d62a4353fd737e2d487c00";
    (old || normalized == include_str!("../pi.ts").replace("\r\n", "\n")).then_some((
        mask,
        Some(path),
        old,
    ))
}

pub(super) fn opencode_template(text: &str) -> Option<(u8, Option<String>, bool)> {
    if text.starts_with("// __CLI_MANAGER_OPENCODE_HOOK__\n") {
        return text
            .contains("CliManagerSessionBridge")
            .then_some((7, None, true));
    }
    let after = text.split_once("spawn(")?.1;
    let mut values = serde_json::Deserializer::from_str(after).into_iter::<String>();
    let path = values.next()?.ok()?;
    let literal = serde_json::to_string(&path).ok()?;
    let source = text.replacen(&literal, "__BINARY__", 1);
    let mask = source
        .split_once("const enabled = ")?
        .1
        .split_once(';')?
        .0
        .parse::<u8>()
        .ok()?;
    if !(1..=7).contains(&mask) {
        return None;
    }
    let normalized = source.replacen(
        &format!("const enabled = {mask};"),
        "const enabled = __MASK__;",
        1,
    );
    (normalized == include_str!("../opencode.js").replace("\r\n", "\n")).then_some((
        mask,
        Some(path),
        false,
    ))
}
