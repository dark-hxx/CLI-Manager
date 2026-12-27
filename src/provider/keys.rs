//! 每个供应商独立排序，显式激活一条。列表次序不是密钥选择策略。
use super::{KeyChange, Language, Managed, Settings, Tool};
use serde::{Deserialize, Serialize};

const LIMIT: usize = 32;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct ProviderKey {
    pub id: u64,
    pub label: String,
    pub enabled: bool,
    pub active: bool,
    pub(super) sealed: Vec<u8>,
}

impl ProviderKey {
    /// 密文指纹，只用于判断密钥是否已更换。
    pub(crate) fn fingerprint(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        (self.id, &self.sealed).hash(&mut hash);
        hash.finish()
    }

    pub(crate) fn first(sealed: Vec<u8>) -> Self {
        Self {
            id: 1,
            label: "Key 1".into(),
            enabled: true,
            active: true,
            sealed,
        }
    }
}

// 不能把旧字段静默当成“没有密钥”，也不能猜两份配置哪一份是新的。
pub(crate) fn upgrade_keys(raw: &mut serde_json::Value, version: u64) -> anyhow::Result<()> {
    if let Some(items) = raw.get_mut("providers").and_then(|v| v.as_array_mut()) {
        for item in items {
            let Some(fields) = item.get_mut("managed").and_then(|v| v.as_object_mut()) else {
                continue;
            };
            if let Some(legacy) = fields.remove("key") {
                anyhow::ensure!(
                    version < 7 && !fields.contains_key("keys"),
                    "Ambiguous provider keys"
                );
                if !legacy.is_null() {
                    let key = ProviderKey::first(serde_json::from_value(legacy)?);
                    fields.insert("keys".into(), serde_json::to_value([key])?);
                }
            }
        }
    }
    Ok(())
}

pub(crate) enum KeyAction<'a> {
    Save {
        id: Option<u64>,
        label: &'a str,
        secret: &'a str,
    },
    Enable(u64, bool),
    Activate(u64),
    Move(u64, isize),
    Delete {
        id: u64,
        replacement: Option<u64>,
    },
}

impl Managed {
    pub(crate) fn import_key(
        &mut self,
        tool: Tool,
        label: &str,
        raw: &str,
        enabled: bool,
        active: bool,
    ) -> bool {
        if self.keys.len() >= LIMIT
            || label.trim() == raw
            || label.trim().is_empty()
            || label.chars().count() > 48
            || label.chars().any(char::is_control)
            || self
                .keys
                .iter()
                .any(|k| k.label.eq_ignore_ascii_case(label) || active && k.active)
            || active && !enabled
            || matches!(raw, "***" | "[REDACTED]")
        {
            return false;
        }
        let Ok(sealed) = self.seal(tool, raw) else {
            return false;
        };
        self.keys.push(ProviderKey {
            id: self.keys.len() as u64 + 1,
            label: label.into(),
            enabled,
            active,
            sealed,
        });
        true
    }

    pub(crate) fn active_key(&self) -> Option<&ProviderKey> {
        self.keys
            .iter()
            .find(|k| k.active && k.enabled && !k.sealed.is_empty())
    }

    /// 名为“额度”的备用密钥只供额度查询，不参与路由，停用也有效。
    pub(crate) fn quota_key(&self) -> Option<&ProviderKey> {
        self.keys.iter().find(|k| {
            let label = k.label.trim();
            !k.active
                && ["额度", "quota", "usage"]
                    .iter()
                    .any(|name| label.eq_ignore_ascii_case(name))
        })
    }

    pub(super) fn valid_keys(&self) -> bool {
        self.keys.len() <= LIMIT
            && self.keys.iter().filter(|k| k.active).count() == usize::from(!self.keys.is_empty())
            && self.keys.iter().enumerate().all(|(index, k)| {
                k.id != 0
                    && (k.enabled || !k.active)
                    && (1..=65536).contains(&k.sealed.len())
                    && !k.label.trim().is_empty()
                    && k.label.chars().count() <= 48
                    && !k.label.chars().any(char::is_control)
                    && self.keys[..index].iter().all(|other| {
                        other.id != k.id && !other.label.eq_ignore_ascii_case(&k.label)
                    })
            })
    }

    fn encrypt(&self, tool: Tool, key: &str, lang: Language) -> Result<Vec<u8>, String> {
        if self.base_url.is_empty() || !Self::valid_key(key) {
            return Err(lang
                .t(
                    "请提供 API 地址和有效的密钥",
                    "Enter an API URL and a valid key",
                )
                .into());
        }
        self.seal(tool, key).map_err(|_| {
            lang.t(
                "密钥加密失败，未保存",
                "Could not encrypt key; nothing saved",
            )
            .into()
        })
    }

    pub(super) fn apply_form_keys(
        &mut self,
        tool: Tool,
        old: Option<&Managed>,
        change: KeyChange<'_>,
        lang: Language,
    ) -> Result<(), String> {
        self.keys = old.map(|o| o.keys.clone()).unwrap_or_default();
        let changed = old.is_some_and(|o| !o.keys.is_empty() && o.base_url != self.base_url);
        if self.keys.len() > 1 && (changed || matches!(change, KeyChange::Remove)) {
            return Err(lang
                .t(
                    "请先在供应商详情中移除其他密钥",
                    "Remove other keys in provider details first",
                )
                .into());
        }
        match change {
            KeyChange::Keep if changed => {
                return Err(lang
                    .t(
                        "地址已改变，请重新填写密钥",
                        "Endpoint changed. Re-enter the key.",
                    )
                    .into());
            }
            KeyChange::Keep => (),
            KeyChange::Remove => self.keys.clear(),
            KeyChange::Selected(id, key) => {
                let sealed = self.encrypt(tool, key, lang)?;
                let target = self
                    .keys
                    .iter_mut()
                    .find(|entry| entry.id == id)
                    .ok_or_else(|| lang.t("找不到所选密钥", "Selected key not found"))?;
                target.sealed = sealed;
            }
            KeyChange::Replace(key) => {
                let sealed = self.encrypt(tool, key, lang)?;
                if let Some(active) = self.keys.iter_mut().find(|k| k.active) {
                    active.sealed = sealed;
                } else {
                    self.keys.push(ProviderKey::first(sealed));
                }
            }
        }
        Ok(())
    }

    fn edit_keys(
        &self,
        action: KeyAction<'_>,
        tool: Tool,
        lang: Language,
    ) -> Result<Vec<ProviderKey>, String> {
        let mut keys = self.keys.clone();
        let index = |id| {
            self.keys
                .iter()
                .position(|k| k.id == id)
                .ok_or_else(|| lang.t("密钥不存在", "Key no longer exists").to_owned())
        };
        let unavailable = lang.t("请先启用要切换的密钥", "Enable the replacement key first");
        let check_replacement = |key: &ProviderKey| -> Result<(), String> {
            if !key.enabled {
                return Err(unavailable.into());
            }
            self.open_key(tool, &key.sealed).map(|_| ()).map_err(|_| {
                lang.t(
                    "无法解密该密钥，请先编辑并重新输入",
                    "Cannot decrypt that key. Edit it and re-enter the value.",
                )
                .into()
            })
        };
        match action {
            KeyAction::Save { id, label, secret } => {
                let label = label.trim();
                if !secret.is_empty() && label == secret {
                    return Err(lang
                        .t(
                            "请勿用密钥本身作为名称",
                            "Do not use the secret as the label",
                        )
                        .into());
                }
                if label.is_empty()
                    || label.chars().count() > 48
                    || label.chars().any(char::is_control)
                    || keys
                        .iter()
                        .any(|k| Some(k.id) != id && k.label.eq_ignore_ascii_case(label))
                {
                    return Err(lang
                        .t(
                            "请填写不重复的名称（最多 48 字）",
                            "Enter a unique label (1–48 characters)",
                        )
                        .into());
                }
                if let Some(id) = id {
                    let entry = &mut keys[index(id)?];
                    if !secret.is_empty() {
                        entry.sealed = self.encrypt(tool, secret, lang)?;
                    }
                    entry.label = label.into();
                } else {
                    if keys.len() >= LIMIT {
                        return Err(lang
                            .t("最多保存 32 条密钥", "Limit of 32 keys reached")
                            .into());
                    }
                    let id = keys
                        .iter()
                        .map(|k| k.id)
                        .max()
                        .unwrap_or_default()
                        .checked_add(1)
                        .ok_or_else(|| lang.t("无法分配密钥编号", "No key ID available"))?;
                    keys.push(ProviderKey {
                        id,
                        label: label.into(),
                        enabled: true,
                        active: keys.is_empty(),
                        sealed: self.encrypt(tool, secret, lang)?,
                    });
                }
            }
            KeyAction::Activate(id) => {
                check_replacement(&keys[index(id)?])?;
                for k in &mut keys {
                    k.active = k.id == id;
                }
            }
            KeyAction::Enable(id, enabled) => {
                let key = &mut keys[index(id)?];
                if !enabled && key.active {
                    return Err(lang
                        .t("请先切换当前密钥", "Switch to another key first")
                        .into());
                }
                key.enabled = enabled;
            }
            KeyAction::Move(id, offset) => {
                let from = index(id)?;
                let to = from.saturating_add_signed(offset).min(keys.len() - 1);
                keys.swap(from, to);
            }
            KeyAction::Delete { id, replacement } => {
                let at = index(id)?;
                if keys[at].active && keys.len() > 1 {
                    let next = replacement
                        .filter(|&other| other != id)
                        .ok_or(unavailable)?;
                    let target = &mut keys[index(next)?];
                    check_replacement(target)?;
                    target.active = true;
                }
                keys.remove(at);
            }
        }
        Ok(keys)
    }
}

impl Settings {
    pub(crate) fn change_key(&mut self, id: u64, action: KeyAction<'_>) -> Result<(), String> {
        let bound = self.provider_in_use(id);
        let (m, tool) = self
            .providers
            .iter_mut()
            .find(|p| p.id == id)
            .and_then(|p| p.managed.as_mut().map(|m| (m, p.tool)))
            .ok_or_else(|| {
                self.lang
                    .t("找不到托管供应商", "Managed provider not found")
            })?;
        let keys = m.edit_keys(action, tool, self.lang)?;
        if bound && keys.is_empty() {
            return Err(self
                .lang
                .t(
                    "请先解除项目绑定或工作区默认，再删除最后一条密钥",
                    "Clear project and workspace defaults before removing the last key",
                )
                .into());
        }
        m.keys = keys;
        Ok(())
    }
}
