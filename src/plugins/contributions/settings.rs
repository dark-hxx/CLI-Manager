//! Declarative form fields. The default's JSON scalar type selects the control.
use super::{AGENT_ACTIVITY, Contributions, Kind, PROJECTS_WRITE, key, label};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choice {
    pub value: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Setting {
    pub key: String,
    pub title: String,
    pub default: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<Choice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<i32>,
}

impl Setting {
    pub(crate) fn range(&self) -> Option<(i32, i32, i32)> {
        let (min, max, step) = (self.min?, self.max?, self.step.unwrap_or(1));
        (min >= -1_000_000 && max <= 1_000_000 && min < max && step > 0 && (max - min) % step == 0)
            .then_some((min, max, step))
    }

    pub(crate) fn accepts(&self, value: &Value) -> bool {
        match &self.default {
            Value::Bool(_) => value.is_boolean(),
            Value::String(_) => value
                .as_str()
                .is_some_and(|v| self.options.iter().any(|o| o.value == v)),
            Value::Number(_) => self.range().is_some_and(|(min, max, step)| {
                value.as_i64().is_some_and(|v| {
                    (i64::from(min)..=i64::from(max)).contains(&v)
                        && (v - i64::from(min)) % i64::from(step) == 0
                })
            }),
            _ => false,
        }
    }

    pub(super) fn valid(&self, kind: Kind) -> bool {
        if self.key == PROJECTS_WRITE
            || !label(&self.title, 144)
            || !(self.group.is_empty() || label(&self.group, 96))
            || !(self.description.is_empty() || label(&self.description, 360))
            || !self.accepts(&self.default)
        {
            return false;
        }
        let unbounded = self.min.is_none() && self.max.is_none() && self.step.is_none();
        match &self.default {
            Value::Bool(_) => {
                unbounded
                    && self.options.is_empty()
                    && (self.key != AGENT_ACTIVITY
                        || (kind == Kind::Native
                            && self.default.as_bool() == Some(false)
                            && self.group.is_empty()
                            && self.description.is_empty()))
            }
            Value::String(_) => {
                let mut seen = HashSet::new();
                kind == Kind::Native
                    && self.key != AGENT_ACTIVITY
                    && unbounded
                    && (2..=16).contains(&self.options.len())
                    && self.options.iter().all(|option| {
                        key(&option.value)
                            && !option.value.contains('.')
                            && seen.insert(&option.value)
                            && label(&option.title, 120)
                    })
            }
            Value::Number(_) => {
                kind == Kind::Native && self.key != AGENT_ACTIVITY && self.options.is_empty()
            }
            _ => false,
        }
    }
}

impl Contributions {
    pub(crate) fn setting_label_limit(&self, key: &str) -> Option<usize> {
        let (prefix, rest) = key.split_once('.')?;
        let (id, option) = if prefix == "option" {
            let (id, option) = rest.rsplit_once('.')?;
            (id, Some(option))
        } else {
            (rest, None)
        };
        let setting = self
            .settings
            .iter()
            .find(|s| s.key == id && id != AGENT_ACTIVITY)?;
        match prefix {
            "settingDesc" if !setting.description.is_empty() => Some(360),
            "settingGroup" if !setting.group.is_empty() => Some(96),
            "option"
                if setting
                    .options
                    .iter()
                    .any(|o| Some(o.value.as_str()) == option) =>
            {
                Some(120)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(field: Value) -> Setting {
        serde_json::from_value(field).unwrap()
    }

    #[test]
    fn bounded_integer_checks_alignment_limits_and_json_types() {
        let mut s =
            parse(json!({"key":"size","title":"Size","default":100,"min":50,"max":150,"step":10}));
        assert!(s.valid(Kind::Native));
        assert!(!s.valid(Kind::Declarative));
        for ok in [50, 60, 150] {
            assert!(s.accepts(&json!(ok)));
        }
        for bad in [
            json!(49),
            json!(53),
            json!(100.0),
            json!("50"),
            json!(true),
            json!(160),
        ] {
            assert!(!s.accepts(&bad));
        }
        s.step = Some(0);
        assert!(!s.valid(Kind::Native));
        s.step = Some(3);
        assert!(!s.valid(Kind::Native));
        s.min = Some(i32::MIN);
        s.max = Some(i32::MAX);
        assert!(!s.valid(Kind::Native));
    }

    #[test]
    fn options_are_closed_localized_and_never_used_for_boolean_operations() {
        let mut c: Contributions=serde_json::from_value(json!({
            "settings":[{"key":"ui.mode","title":"Mode","description":"Help","group":"Main","default":"auto",
                "options":[{"value":"auto","title":"Auto"},{"value":"manual","title":"Manual"}]}]
        })).unwrap();
        c.validate(Kind::Native).unwrap();
        assert!(c.settings[0].accepts(&json!("manual")));
        assert!(!c.settings[0].accepts(&json!("other")));
        assert_eq!(c.setting_label_limit("option.ui.mode.manual"), Some(120));
        assert_eq!(c.setting_label_limit("settingGroup.ui.mode"), Some(96));
        assert_eq!(c.setting_label_limit("settingDesc.ui.mode"), Some(360));
        assert_eq!(c.setting_label_limit("option.ui.mode.other"), None);
        c.commands = serde_json::from_value(
            json!([{"id":"toggle","title":"Toggle","action":{"toggle":"ui.mode"}}]),
        )
        .unwrap();
        assert!(c.validate(Kind::Native).is_err());
        c.commands.clear();
        c.settings[0].options[0].value = "manual".into();
        c.settings[0].default = json!("manual");
        assert!(c.validate(Kind::Native).is_err());
    }
}
