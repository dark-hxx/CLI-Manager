use super::{Language, Tool, parse_env};
use crate::connections::{Connections, PROXY_KEYS, ProjectProxy};
use anyhow::{Result, ensure};

pub(super) struct Bootstrap {
    pub ready: String,
    pub input: String,
}

pub(super) fn prepare(
    proxy: Option<&ProjectProxy>,
    env: &str,
    lang: Language,
    args: &mut Vec<String>,
) -> Result<Option<Bootstrap>> {
    let Some(proxy) = proxy else { return Ok(None) };
    let mut vars = parse_env(env, lang).map_err(anyhow::Error::msg)?;
    vars.retain(|name, _| PROXY_KEYS.iter().any(|key| name.eq_ignore_ascii_case(key)));
    if vars.is_empty() && !matches!(proxy, ProjectProxy::Custom(_) | ProjectProxy::Direct) {
        return Ok(None);
    }
    Connections::default()
        .for_project(proxy)
        .apply_rule(Tool::Ssh, &mut vars, false)?;
    let ready = uuid::Uuid::new_v4().simple().to_string();
    let mut command = format!(
        "stty -echo && printf '\\033]0;{ready}\\007' && IFS= read -r tag && [ x$tag = x{ready} ] || exit 1; "
    );
    let mut input = format!("{ready}\r");
    for key in PROXY_KEYS {
        let Some((_, value)) = vars.iter().find(|(name, _)| name.eq_ignore_ascii_case(key)) else {
            continue;
        };
        let lower = key.to_ascii_lowercase();
        if value.is_empty() {
            command.push_str(&format!("unset {key} {lower}; "));
        } else {
            ensure!(
                !value.chars().any(char::is_control),
                "Invalid SSH proxy value"
            );
            command.push_str(&format!("{key}=; "));
            let mut rest = value.as_str();
            while !rest.is_empty() {
                let end = rest.floor_char_boundary(1024);
                input.push_str(&rest[..end]);
                input.push('\r');
                command.push_str(&format!(
                    "IFS= read -r part || exit 1; {key}=${{{key}}}$part; "
                ));
                rest = &rest[end..];
            }
            command.push_str(&format!("export {key} {lower}=${key}; "));
        }
    }
    command.push_str("stty echo && exec ${SHELL:-/bin/sh} -l");
    args.insert(0, "-tt".into());
    args.push(crate::platform::shell::remote_command(command));
    Ok(Some(Bootstrap { ready, input }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_proxy_is_project_only_and_never_in_process_arguments() -> Result<()> {
        let lang = Language::English;
        let mut args = vec!["example.invalid".into()];
        for mode in [
            ProjectProxy::Follow,
            ProjectProxy::System,
            ProjectProxy::Global,
        ] {
            assert!(prepare(Some(&mode), "{}", lang, &mut args)?.is_none());
        }
        let proxy = serde_json::from_str(
            r#"{"Custom":{"url":"http://127.0.0.1:6789","bypass":"test.local"}}"#,
        )?;
        let env = r#"{"http_proxy":"manual","IGNORED":"local only"}"#;
        let request = prepare(Some(&proxy), env, lang, &mut args)?.unwrap();
        assert_eq!(args[0], "-tt");
        let command = args.last().unwrap();
        assert!(command.contains(&request.ready) && command.contains("stty -echo"));
        assert!(!command.contains("manual") && !command.contains("127.0.0.1"));
        assert!(!request.input.contains("local only"));
        assert!(request.input.contains("manual\rhttp://127.0.0.1:6789\r"));
        assert!(request.input.contains("localhost,127.0.0.1,::1,test.local"));
        Ok(())
    }
}
