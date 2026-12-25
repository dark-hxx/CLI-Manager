//! Host-confirmed component operations. The worker never receives a command
//! line, an executable path or a choice of action from the sidecar.
use super::*;
use serde::de::DeserializeOwned;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request<T> {
    pub action: String,
    pub request: T,
}

pub fn read<T: DeserializeOwned>(input: impl Read) -> io::Result<Request<T>> {
    let mut buf = Vec::new();
    input.take(1025).read_to_end(&mut buf)?;
    if buf.len() > 1024 {
        return Err(invalid());
    }
    let frame: Request<Value> = serde_json::from_slice(&buf)?;
    if !independent(&frame.action) || !frame.request.is_object() {
        return Err(invalid());
    }
    Ok(Request {
        action: frame.action,
        request: serde_json::from_value(frame.request)?,
    })
}

/// Call before normal terminal / panel dispatch. Returns true only for the
/// independent entry. Report a short, display-safe error; never return secrets.
pub fn serve<T: DeserializeOwned>(
    run: impl FnOnce(Request<T>) -> Result<(), String>,
) -> io::Result<bool> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(std::ffi::OsStr::new("--clim-component-v2")) {
        return Ok(false);
    }
    if args.next().is_some() {
        return Err(invalid());
    }
    let error = read(io::stdin().lock())
        .map_err(|_| "Invalid component ticket".to_owned())
        .and_then(run)
        .err();
    let mut out = serde_json::to_vec(&json!({"error":error}))?;
    if out.len() > 1024
        || error
            .as_ref()
            .is_some_and(|s| s.is_empty() || s.len() > 512 || s.chars().any(char::is_control))
    {
        out = serde_json::to_vec(&json!({"error":"Service operation failed"}))?;
    }
    io::stdout().lock().write_all(&out)?;
    Ok(true)
}

fn independent(action: &str) -> bool {
    matches!(
        action,
        "component.start" | "component.restart" | "component.listen"
    )
}

pub(super) fn grant(action: &str, component: Option<bool>) -> io::Result<()> {
    let reserved = independent(action)
        || matches!(
            action,
            "component.stop"
                | "component.check"
                | "component.install"
                | "component.update"
                | "component.uninstall"
        );
    if reserved.then_some(true) != component {
        return Err(invalid());
    }
    Ok(())
}

pub(super) fn callback(action: &str, reply: &Value) -> io::Result<Option<&'static str>> {
    Ok(match reply["service"].as_str() {
        Some("componentV2") if independent(action) => Some("componentResult"),
        Some("githubRelease")
            if matches!(
                action,
                "component.check" | "component.install" | "component.update"
            ) =>
        {
            Some("releaseFile")
        }
        Some("importProfile")
            if matches!(action, "workspace.import.codex" | "workspace.import.claude") =>
        {
            Some("profileResult")
        }
        Some("componentV2" | "githubRelease" | "importProfile") => return Err(invalid()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entry_binds_only_known_actions_and_bounded_objects() {
        let valid = json!({"action":"component.restart","request":{"port":42}});
        assert_eq!(
            read::<Value>(valid.to_string().as_bytes()).unwrap().request["port"],
            42
        );
        for bad in [
            json!({"action":"component.stop","request":{}}),
            json!({"action":"component.start","request":"no"}),
            json!({"action":"component.start","request":{},"cmd":"extra"}),
            json!({"action":"component.restart","request":{"p":" ".repeat(1024)}}),
        ] {
            assert!(read::<Value>(bad.to_string().as_bytes()).is_err());
        }
        assert!(grant("component.unknown", Some(true)).is_err());
        assert!(callback("component.stop", &json!({"service":"componentV2"})).is_err());
        assert!(callback("workspace.sync", &json!({"service":"importProfile"})).is_err());
    }
}
