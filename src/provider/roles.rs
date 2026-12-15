use super::{Managed, Tool, model_name};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ClaudeRole {
    Sonnet,
    Opus,
    Fable,
    Haiku,
    Subagent,
}

impl ClaudeRole {
    pub const ALL: [Self; 5] = [
        Self::Sonnet,
        Self::Opus,
        Self::Fable,
        Self::Haiku,
        Self::Subagent,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Sonnet => "ANTHROPIC_DEFAULT_SONNET_MODEL",
            Self::Opus => "ANTHROPIC_DEFAULT_OPUS_MODEL",
            Self::Fable => "ANTHROPIC_DEFAULT_FABLE_MODEL",
            Self::Haiku => "ANTHROPIC_DEFAULT_HAIKU_MODEL",
            Self::Subagent => "CLAUDE_CODE_SUBAGENT_MODEL",
        }
    }

    pub fn label_key(self) -> Option<String> {
        (self != Self::Subagent).then(|| format!("{}_NAME", self.key()))
    }
}

pub(crate) fn strip_one_m(model: &str) -> &str {
    let value = model.trim_end();
    if let Some((id, suffix)) = value.split_at_checked(value.len().saturating_sub(4))
        && suffix.eq_ignore_ascii_case("[1m]")
    {
        id.trim_end()
    } else {
        value
    }
}

impl Managed {
    pub(super) fn valid_roles(&self, tool: Tool) -> bool {
        if self.claude_roles.is_empty() {
            return true;
        }
        tool == Tool::Claude
            && self.claude_roles.iter().all(|(name, value)| {
                ClaudeRole::ALL.iter().any(|role| {
                    if name == role.key() {
                        let base = strip_one_m(value);
                        model_name(value)
                            && !base.is_empty()
                            && strip_one_m(base) == base
                            && (*role != ClaudeRole::Haiku || base == value)
                    } else {
                        role.label_key().as_ref() == Some(name)
                            && self.claude_roles.contains_key(role.key())
                            && !value.trim().is_empty()
                            && value.chars().count() <= 512
                            && !value.chars().any(char::is_control)
                    }
                })
            })
    }
}
