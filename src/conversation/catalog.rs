//! 可选的模型与思考强度。只读 CLI 自己写在本机的清单，不联网，也不启动 CLI。
use crate::model::Tool;
use serde_json::Value;
use std::{collections::HashSet, fs, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Model {
    /// 交给 CLI 的名称。
    pub(super) id: String,
    pub(super) name: String,
    pub(super) note: String,
    /// 由弱到强。清单没写明时为空。
    pub(super) efforts: Vec<String>,
}

const MAX_FILE: u64 = 8 * 1024 * 1024;
/// 由弱到强的全部写法，不在清单里的当前值按它插进去。
const ORDER: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

fn read(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() <= MAX_FILE)
        .then(|| fs::read_to_string(path).ok())
        .flatten()
}

/// `home` 是 Codex 的配置目录。没有清单时返回空，由调用方改用 CLI 自己的选择菜单。
pub(super) fn codex(home: &Path) -> Vec<Model> {
    let config = read(&home.join("config.toml")).and_then(|text| text.parse::<toml::Table>().ok());
    let custom = config
        .as_ref()
        .and_then(|config| config.get("model_catalog_json")?.as_str())
        .map(|path| home.join(path.trim()));
    let mut seen = HashSet::new();
    custom
        .into_iter()
        .chain([home.join("models_cache.json")])
        .filter_map(|path| serde_json::from_str::<Value>(&read(&path)?).ok())
        .flat_map(|value| listed(&value))
        .filter(|model| seen.insert(model.id.clone()))
        .collect()
}

/// 只列 CLI 自己会放进选择菜单的，按它的优先顺序。
fn listed(value: &Value) -> Vec<Model> {
    let word = |value: &Value| {
        let text = value.as_str().map(str::trim).unwrap_or_default();
        text.chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect::<String>()
    };
    let mut models: Vec<(i64, Model)> = value["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| matches!(model["visibility"].as_str(), None | Some("list")))
        .filter_map(|model| {
            let id = word(&model["slug"]);
            let name = word(&model["display_name"]);
            let efforts = model["supported_reasoning_levels"].as_array();
            let efforts = efforts.into_iter().flatten().map(|l| word(&l["effort"]));
            let priority = model["priority"].as_i64().unwrap_or(i64::MAX);
            let model = Model {
                name: if name.is_empty() { id.clone() } else { name },
                note: word(&model["description"]),
                efforts: efforts.filter(|level| usable(level)).collect(),
                id,
            };
            usable(&model.id).then_some((priority, model))
        })
        .collect();
    models.sort_by_key(|(priority, _)| *priority);
    models.into_iter().map(|(_, model)| model).collect()
}

/// 会拼进一条 CLI 命令，只接受不含空白与控制符的名称。
pub(super) fn usable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/[]@+-".contains(c))
}

/// Claude Code 的别名由它自己解析到最新版本。
pub(super) fn claude(chinese: bool) -> Vec<Model> {
    let model = |id: &str, name: &str, zh: &str, en: &str| Model {
        id: id.into(),
        name: name.into(),
        note: if chinese { zh } else { en }.into(),
        efforts: Vec::new(),
    };
    vec![
        model("opus", "Opus", "适合复杂推理", "For complex reasoning"),
        model("sonnet", "Sonnet", "适合日常编码", "For everyday coding"),
        model("haiku", "Haiku", "快速、省用量", "Fast and light on usage"),
        model(
            "fable",
            "Fable",
            "适合最难、最耗时的任务",
            "For the hardest, longest tasks",
        ),
        model(
            "opusplan",
            "Opus Plan",
            "计划用 Opus，执行用 Sonnet",
            "Opus plans, Sonnet executes",
        ),
        model(
            "default",
            "Default",
            "账号的默认模型",
            "Your account's default",
        ),
    ]
}

fn loose(name: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or(name);
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// 两种写法是不是同一个模型，忽略大小写与分隔符。
pub(super) fn same(a: &str, b: &str) -> bool {
    a == b || (!loose(a).is_empty() && loose(a) == loose(b))
}

/// 会话现在用的是清单里的哪一个。界面与记录的写法不同，忽略大小写与分隔符。
pub(super) fn current<'a>(models: &'a [Model], shown: &str) -> Option<&'a Model> {
    let exact = models.iter().find(|m| m.name == shown || m.id == shown);
    exact.or_else(|| {
        let shown = loose(shown);
        models
            .iter()
            .find(|m| !shown.is_empty() && (loose(&m.id) == shown || loose(&m.name) == shown))
    })
}

fn graded(level: &str) -> bool {
    ORDER.contains(&level)
}

/// 不分强弱、不放上滑杆的几种，例如 Codex 的 `persistent`（持续处理长任务）。
pub(super) fn modes(model: Option<&Model>, now: Option<&str>) -> Vec<String> {
    let known = model.map(|m| m.efforts.as_slice()).unwrap_or_default();
    let mut modes: Vec<String> = known.iter().filter(|l| !graded(l)).cloned().collect();
    if let Some(now) = now.filter(|now| usable(now) && !graded(now))
        && !modes.iter().any(|mode| mode == now)
    {
        modes.push(now.to_owned());
    }
    modes
}

/// 滑杆上的几档，由弱到强。现在用的一档总在里面，除非它不分强弱。
pub(super) fn efforts(tool: Tool, model: Option<&Model>, now: Option<&str>) -> Vec<String> {
    let known = model.map(|m| m.efforts.as_slice()).unwrap_or_default();
    let known: Vec<String> = known.iter().filter(|l| graded(l)).cloned().collect();
    let mut levels = if !known.is_empty() {
        known
    } else {
        let basic: &[&str] = if tool == Tool::Claude {
            &["low", "medium", "high", "xhigh", "max"]
        } else {
            &["low", "medium", "high", "xhigh"]
        };
        basic.iter().map(|level| (*level).to_owned()).collect()
    };
    if let Some(now) = now.filter(|now| graded(now) && !levels.iter().any(|l| l == now)) {
        let rank = |level: &str| {
            ORDER
                .iter()
                .position(|o| *o == level)
                .unwrap_or(ORDER.len())
        };
        let at = levels.iter().position(|level| rank(level) > rank(now));
        levels.insert(at.unwrap_or(levels.len()), now.to_owned());
    }
    levels
}

/// CLI 选择菜单里的写法对应哪一档，例如 `High (default) (current)`、`Extra high`。
pub(super) fn level(label: &str) -> Option<&'static str> {
    let name = label.split('(').next().unwrap_or(label).trim();
    let id = match name.to_ascii_lowercase().as_str() {
        "extra high" | "xhigh" => "xhigh",
        name => return ORDER.iter().find(|id| **id == name).copied(),
    };
    Some(id)
}

pub(super) fn title(level: &str) -> String {
    if level == "xhigh" {
        return "Extra high".into();
    }
    let mut chars = level.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub(super) fn note(level: &str) -> (&'static str, &'static str) {
    match level {
        "none" => ("不推理，直接回答", "Answers without reasoning"),
        "minimal" => ("几乎不推理，最快", "Barely reasons, fastest"),
        "low" => (
            "明确的小改动和简单问答，响应最快",
            "Small, clear changes and quick answers",
        ),
        "medium" => ("日常编码与一般问题", "Everyday coding and questions"),
        "high" => (
            "需要验证、可能有边界情况的工作",
            "Work that needs checking and has edge cases",
        ),
        "xhigh" => (
            "复杂的多步骤任务和疑难问题，用量更多",
            "Complex, multi-step problems; uses more",
        ),
        "max" => (
            "最难的问题，不计时间与用量",
            "The hardest problems, whatever it takes",
        ),
        "ultra" => (
            "最深的推理，并自动把任务分派出去",
            "Deepest reasoning, delegates work on its own",
        ),
        "persistent" => (
            "持续处理耗时长的任务",
            "Keeps working on long-running tasks",
        ),
        _ => ("", ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_codex_list_keeps_its_order_and_drops_what_it_hides() -> std::io::Result<()> {
        let home = tempfile::tempdir()?;
        assert!(codex(home.path()).is_empty());
        fs::write(
            home.path().join("models_cache.json"),
            json!({"models":[
                {"slug":"gpt-6-luna","display_name":"GPT-6 Luna","priority":2,"visibility":"list"},
                {"slug":"secret","display_name":"X","priority":0,"visibility":"hide"},
                {"slug":"gpt-6.3-astra","display_name":"GPT-6.3 Astra","priority":1,"description":"最新",
                 "supported_reasoning_levels":[{"effort":"low"},{"effort":"high"},{"effort":"bad level"}]},
                {"slug":"has space","display_name":"Y"},{"display_name":"no slug"}
            ]})
            .to_string(),
        )?;
        fs::write(
            home.path().join("mine.json"),
            json!({"models":[{"slug":"gpt-6.3-astra","display_name":"GPT-6.3 Astra · 豆包API"}]})
                .to_string(),
        )?;
        let ids = |models: &[Model]| models.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let models = codex(home.path());
        assert_eq!(ids(&models), ["gpt-6.3-astra", "gpt-6-luna"]);
        assert_eq!(models[0].efforts, ["low", "high"]);
        // 自己指定的清单优先，同名的不重复。
        fs::write(
            home.path().join("config.toml"),
            "model_catalog_json='mine.json'\n",
        )?;
        let models = codex(home.path());
        assert_eq!(ids(&models), ["gpt-6.3-astra", "gpt-6-luna"]);
        assert_eq!(models[0].name, "GPT-6.3 Astra · 豆包API");
        let found = current(&models, "GPT-6.3 Astra · 豆包API").unwrap();
        assert_eq!(found.id, "gpt-6.3-astra");
        assert_eq!(current(&models, "GPT-6 Luna").unwrap().id, "gpt-6-luna");
        assert!(current(&models, "别的").is_none());
        Ok(())
    }

    #[test]
    fn the_level_in_use_is_always_on_the_slider() {
        let model = |levels: &[&str]| Model {
            id: "m".into(),
            name: "M".into(),
            note: String::new(),
            efforts: levels.iter().map(|s| s.to_string()).collect(),
        };
        let levels = |tool, model: Option<&Model>, now| efforts(tool, model, now).join(" ");
        assert_eq!(
            levels(Tool::Codex, None, Some("high")),
            "low medium high xhigh"
        );
        assert_eq!(
            levels(Tool::Claude, None, None),
            "low medium high xhigh max"
        );
        assert_eq!(
            levels(Tool::Codex, Some(&model(&["low", "high"])), Some("medium")),
            "low medium high"
        );
        assert_eq!(
            levels(Tool::Codex, Some(&model(&["low"])), Some("persistent")),
            "low"
        );
        // 不分强弱的单独列出，不排在「更聪明」那一端。
        let astra = model(&["low", "max", "ultra", "persistent"]);
        assert_eq!(levels(Tool::Codex, Some(&astra), None), "low max ultra");
        assert_eq!(modes(Some(&astra), Some("low")), ["persistent"]);
        assert_eq!(modes(None, Some("persistent")), ["persistent"]);
        assert!(modes(None, Some("high")).is_empty());
    }

    #[test]
    fn menu_labels_map_to_levels() {
        for (label, id) in [
            ("Low", Some("low")),
            ("High (default) (current)", Some("high")),
            ("Extra high", Some("xhigh")),
            ("Persistent", None),
            ("More reasoning…", None),
        ] {
            assert_eq!(level(label), id, "{label}");
        }
        assert_eq!(
            (title("xhigh"), title("low")),
            ("Extra high".into(), "Low".into())
        );
    }

    #[test]
    fn names_that_could_change_the_command_are_refused() {
        assert!(usable("sub2/gpt-6.1-sol") && usable("claude-opus-5-6[1m]"));
        for name in ["", "a b", "-x", "a\nb", "a;rm", "模型"] {
            assert!(!usable(name), "{name:?}");
        }
    }
}
