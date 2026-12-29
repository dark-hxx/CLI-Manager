//! 可选的模型与思考强度。只读 CLI 自己写在本机的清单，不联网，也不启动 CLI。
use super::screen::Menu;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Model {
    /// 交给 CLI 的名称。
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) note: String,
    /// 由弱到强。清单没写明时为空。
    pub(crate) efforts: Vec<String>,
}

/// 由弱到强的全部写法，不在清单里的当前值按它插进去。
const ORDER: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

/// 会拼进一条 CLI 命令，只接受不含空白与控制符的名称。
pub(crate) fn usable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 160
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._:/[]@+-".contains(c))
}

fn loose(name: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or(name);
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// 两种写法是不是同一个模型，忽略大小写与分隔符。
pub(crate) fn same(a: &str, b: &str) -> bool {
    a == b || (!loose(a).is_empty() && loose(a) == loose(b))
}

/// 会话现在用的是清单里的哪一个。界面与记录的写法不同，忽略大小写与分隔符。
pub(crate) fn current<'a>(models: &'a [Model], shown: &str) -> Option<&'a Model> {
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
pub(crate) fn modes(model: Option<&Model>, now: Option<&str>) -> Vec<String> {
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
pub(crate) fn efforts(basic: &[&str], model: Option<&Model>, now: Option<&str>) -> Vec<String> {
    let known = model.map(|m| m.efforts.as_slice()).unwrap_or_default();
    let known: Vec<String> = known.iter().filter(|l| graded(l)).cloned().collect();
    let mut levels = if !known.is_empty() {
        known
    } else {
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
pub(crate) fn level(label: &str) -> Option<&'static str> {
    let name = label.split('(').next().unwrap_or(label).trim();
    let id = match name.to_ascii_lowercase().as_str() {
        "extra high" | "xhigh" => "xhigh",
        name => return ORDER.iter().find(|id| **id == name).copied(),
    };
    Some(id)
}

pub(crate) fn title(level: &str) -> String {
    if level == "xhigh" {
        return "Extra high".into();
    }
    let mut chars = level.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub(crate) fn note(level: &str) -> (&'static str, &'static str) {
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

/// 菜单里哪几项是强度，由弱到强。
pub(crate) fn ladder(menu: &Menu) -> Option<Vec<(usize, &'static str)>> {
    let title = menu.title.to_ascii_lowercase();
    if !title.contains("reasoning") {
        return None;
    }
    let known: Vec<_> = menu
        .choices
        .iter()
        .enumerate()
        .filter_map(|(index, choice)| Some((index, level(&choice.label)?)))
        .collect();
    (known.len() >= 2).then_some(known)
}

/// `claude-opus-5-6-20260801` → `Opus 5.6`；认不出的照原样显示。
pub(crate) fn model_label(raw: &str) -> String {
    let name = raw.rsplit('/').next().unwrap_or(raw);
    let name = name.split('[').next().unwrap_or(name);
    // Codex 界面把 `gpt-6.3-astra` 写作 `GPT-6.3 Astra`。
    if let Some(rest) = name.strip_prefix("gpt-") {
        let words = rest.split('-').map(|word| {
            let mut chars = word.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase());
            first.into_iter().chain(chars).collect::<String>()
        });
        return format!("GPT-{}", words.collect::<Vec<_>>().join(" "));
    }
    // Antigravity 把 `gemini-3-8-flash` 写作 `Gemini 3.8 Flash`。
    let (brand, rest) = match (name.strip_prefix("claude-"), name.strip_prefix("gemini-")) {
        (Some(rest), _) => (None, rest),
        (_, Some(rest)) => (Some("Gemini"), rest),
        _ => return name.to_owned(),
    };
    let mut words = Vec::new();
    let mut version = Vec::new();
    for part in rest.split('-') {
        if part.len() <= 2 && part.bytes().all(|b| b.is_ascii_digit()) {
            version.push(part);
        } else if !part.bytes().all(|b| b.is_ascii_digit()) {
            let mut chars = part.chars();
            words.extend(
                chars
                    .next()
                    .map(|c| format!("{}{}", c.to_uppercase(), chars.as_str())),
            );
        }
    }
    let version = (!version.is_empty()).then(|| version.join("."));
    match brand {
        Some(brand) => std::iter::once(brand.to_owned())
            .chain(version)
            .chain(words)
            .collect::<Vec<_>>()
            .join(" "),
        None => {
            words.extend(version);
            words.join(" ")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Tool;

    #[test]
    fn the_level_in_use_is_always_on_the_slider() {
        let model = |levels: &[&str]| Model {
            id: "m".into(),
            name: "M".into(),
            note: String::new(),
            efforts: levels.iter().map(|s| s.to_string()).collect(),
        };
        let levels = |tool, model: Option<&Model>, now| {
            let basic = crate::cli::adapter(tool).unwrap().levels();
            efforts(basic, model, now).join(" ")
        };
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
