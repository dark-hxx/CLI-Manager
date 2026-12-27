use crate::{
    Client, View, clean,
    core::{Binding, key},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
mod overview;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("—")
}

fn list(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .context("Core 列表格式不兼容")
}

#[derive(Default)]
pub struct Choices {
    pub(super) english: bool,
    pub(crate) edit_binding: bool,
    project_page: usize,
    project_query: String,
    projects: Vec<overview::Project>,
    pending: Option<overview::Project>,
    displayed_project: Option<String>,
}

impl Choices {
    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        if self.english { en } else { zh }
    }

    fn paging(&self, mut v: View, id: &str, label: &str, page: usize, pages: usize) -> View {
        let button = |n: usize| format!("{id}.{n}");
        if page > 0 {
            v = v.action(button(page - 1), format!("‹ {label} {}/{}", page, pages));
        }
        if page + 1 < pages {
            v = v.action(
                button(page + 1),
                format!("{label} {}/{} ›", page + 2, pages),
            );
        }
        v
    }
}

#[test]
fn legacy_bindings_roundtrip_without_migration() -> Result<()> {
    let legacy = serde_json::json!({
        "project":"remote","name":"demo","session":"current",
        "profiles":{"codex":"old"},"sources":{"codex":24},
        "core_choices":["codex"],"follow":["claude"],"mappings":{"claude":{"25":"missing"}}
    });
    let binding: Binding = serde_json::from_value(legacy.clone())?;
    assert_eq!(serde_json::to_value(binding)?, legacy);
    Ok(())
}
