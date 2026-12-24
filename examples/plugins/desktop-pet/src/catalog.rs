//! No archive entry is ever extracted. Only validated metadata and its one WebP
//! are repacked into the plugin's own storage. External directories stay read-only.
use crate::sheet::Sheet;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Seek, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const MB: u64 = 1024 * 1024;
const JSON: u64 = 64 * 1024;
const WEBP: u64 = 20 * MB;
const MAX_ITEMS: usize = 128;
const SELECT: &str = "current-pet.txt";

#[derive(Deserialize, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    id: String,
    display_name: String,
    spritesheet_path: String,
    #[serde(default)]
    sprite_version_number: Option<u32>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    description: String,
}

fn safe_name(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or("").to_ascii_lowercase();
    !s.is_empty()
        && s.len() <= 180
        && !s.ends_with([' ', '.'])
        && !s.contains(['\\', ':', '/', '*', '?', '"', '<', '>', '|'])
        && !s.chars().any(char::is_control)
        && !matches!(
            stem.as_str(),
            "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
        )
        && !((stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.chars().count() == 4
            && stem.chars().last().is_some_and(char::is_numeric))
}

fn safe_relative(s: &str) -> bool {
    s.split('/').count() <= 4 && s.split('/').all(safe_name)
}

fn valid_id(s: &str) -> bool {
    safe_name(s)
        && s.len() <= 72
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn parse(raw: &[u8]) -> Result<Manifest> {
    let mut m: Manifest = serde_json::from_slice(raw).context("清单格式错误 / Invalid pet.json")?;
    m.id = m.id.trim().to_owned();
    m.display_name = m.display_name.trim().to_owned();
    m.spritesheet_path = m.spritesheet_path.trim().to_owned();
    ensure!(
        valid_id(&m.id)
            && !m.display_name.is_empty()
            && m.display_name.chars().count() <= 120
            && !m
                .display_name
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
            && m.description.chars().count() <= 1000
            && matches!(
                m.kind.as_deref(),
                None | Some("object" | "person" | "animal" | "creature")
            )
            && matches!(m.sprite_version_number, None | Some(1 | 2)),
        "无效的 Codex 宠物清单 / Invalid Codex pet"
    );
    ensure!(
        safe_relative(&m.spritesheet_path)
            && m.spritesheet_path.to_ascii_lowercase().ends_with(".webp"),
        "精灵图路径无效 / Invalid sprite path"
    );
    Ok(m)
}

fn plain(path: &Path, dir: bool) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| {
        m.file_attributes() & 0x400 == 0 && if dir { m.is_dir() } else { m.is_file() }
    })
}

fn limited(mut reader: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.by_ref().take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        !bytes.is_empty() && bytes.len() as u64 <= limit,
        "文件为空或过大 / Empty or oversized file"
    );
    Ok(bytes)
}

fn open(path: &Path, limit: u64) -> Result<File> {
    ensure!(
        plain(path, false),
        "拒绝链接或缺少文件 / Missing file or link"
    );
    let file = File::open(path)?;
    ensure!(file.metadata()?.len() <= limit, "文件过大 / File too large");
    Ok(file)
}

struct Pack {
    manifest: Manifest,
    bytes: Vec<u8>,
}

impl Pack {
    fn from_folder(dir: &Path, load: bool) -> Result<Self> {
        ensure!(plain(dir, true), "无效宠物目录 / Invalid folder");
        let manifest = parse(&limited(open(&dir.join("pet.json"), JSON)?, JSON)?)?;
        let mut path = dir.to_owned();
        let mut parts = manifest.spritesheet_path.split('/').peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            if parts.peek().is_some() {
                ensure!(plain(&path, true), "无效图片目录 / Invalid asset folder");
            }
        }
        let file = open(&path, WEBP)?;
        Ok(Self {
            manifest,
            bytes: if load { limited(file, WEBP)? } else { vec![] },
        })
    }

    fn archive(reader: impl Read + Seek, load: bool) -> Result<Self> {
        let mut zip = ZipArchive::new(reader).context("ZIP 无效 / Invalid ZIP")?;
        ensure!(zip.len() <= 40, "ZIP 项过多 / Too many entries");
        let mut names = HashSet::new();
        let mut total = 0u64;
        let mut root = None;
        for i in 0..zip.len() {
            let f = zip.by_index(i)?;
            let name = f.name().strip_suffix('/').unwrap_or(f.name());
            ensure!(
                safe_relative(name)
                    && names.insert(name.to_ascii_lowercase())
                    && !f.is_symlink()
                    && !f.encrypted(),
                "不安全的 ZIP 路径 / Unsafe ZIP entry"
            );
            total = total.saturating_add(f.size());
            ensure!(total <= 30 * MB, "ZIP 解压超限 / Archive too large");
            if f.is_dir() {
                continue;
            }
            if name.rsplit('/').next() == Some("pet.json") {
                ensure!(
                    root.is_none() && f.size() <= JSON,
                    "清单冲突或过大 / Invalid manifest"
                );
                root = Some(name.to_owned());
            } else {
                ensure!(
                    [".webp", ".png", ".svg"]
                        .iter()
                        .any(|ext| name.to_ascii_lowercase().ends_with(ext))
                        && f.size() <= WEBP,
                    "ZIP 中包含非图片文件 / Unsupported file in ZIP"
                );
            }
        }
        let root = root.context("找不到 pet.json / Missing pet.json")?;
        let manifest = parse(&limited(zip.by_name(&root)?, JSON)?)?;
        let image = format!(
            "{}{}",
            &root[..root.len() - "pet.json".len()],
            manifest.spritesheet_path
        );
        let file = zip.by_name(&image).context("缺少精灵图 / Missing sprite")?;
        Ok(Self {
            manifest,
            bytes: if load { limited(file, WEBP)? } else { vec![] },
        })
    }

    fn decode(&self) -> Result<Sheet> {
        Sheet::decode(
            &self.bytes,
            self.manifest.sprite_version_number.unwrap_or(1),
        )
        .context("无法读取 Codex 精灵图 / Invalid Codex sprite")
    }

    fn save(&self, folder: &Path) -> Result<()> {
        if !folder.try_exists()? {
            fs::create_dir(folder)?;
        }
        ensure!(plain(folder, true), "存储目录无效 / Invalid storage");
        let mut tmp = NamedTempFile::new_in(folder)?;
        let mut zip = ZipWriter::new(tmp.as_file_mut());
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zip.start_file("pet.json", options)?;
        let raw = serde_json::to_vec(&self.manifest)?;
        ensure!(raw.len() as u64 <= JSON, "清单过大 / Manifest too large");
        zip.write_all(&raw)?;
        zip.start_file(&self.manifest.spritesheet_path, options)?;
        zip.write_all(&self.bytes)?;
        zip.finish()?.sync_all()?;
        tmp.persist(folder.join(format!("{}.zip", self.manifest.id)))?;
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Local,
    Codex,
    Legacy,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "本地 / Local",
            Self::Codex => "Codex",
            Self::Legacy => "CLI-Manager",
        }
    }
    fn key(self, id: &str) -> String {
        let origin = match self {
            Self::Local => "local",
            Self::Codex => "codex",
            Self::Legacy => "cli",
        };
        format!("{origin}:{id}")
    }
}

pub struct Entry {
    pub name: String,
    pub source: Source,
    pub key: String,
    path: PathBuf,
}

pub struct Selection {
    pub sheet: Option<Box<Sheet>>,
    pub key: String,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            sheet: None,
            key: "mikan".to_owned(),
        }
    }
}

fn read_pack(path: &Path, source: Source, load: bool) -> Result<Pack> {
    if source == Source::Local {
        Pack::archive(open(path, 25 * MB)?, load)
    } else {
        Pack::from_folder(path, load)
    }
}

impl Entry {
    pub fn load(&self) -> Result<Selection> {
        let pack = read_pack(&self.path, self.source, true)?;
        ensure!(
            self.source.key(&pack.manifest.id) == self.key,
            "宠物已更改 / Pet changed"
        );
        Ok(Selection {
            sheet: Some(Box::new(pack.decode()?)),
            key: self.key.clone(),
        })
    }
}

pub struct Catalog {
    pub local: PathBuf,
    profile: Option<PathBuf>,
}

impl Catalog {
    pub fn new(local: PathBuf, profile: Option<PathBuf>) -> Self {
        Self { local, profile }
    }
    fn packs(&self) -> PathBuf {
        self.local.join("pets")
    }

    pub fn scan(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        self.list(&self.packs(), Source::Local, &mut entries);
        if let Some(home) = &self.profile {
            for (base, source) in [
                (".codex/pets", Source::Codex),
                (".cli-manager/pets/installed", Source::Legacy),
            ] {
                let mut path = home.clone();
                if base.split('/').all(|part| {
                    path.push(part);
                    plain(&path, true)
                }) {
                    self.list(&path, source, &mut entries);
                }
            }
        }
        entries
    }

    fn list(&self, root: &Path, source: Source, entries: &mut Vec<Entry>) {
        if !plain(root, true) {
            return;
        }
        let Ok(files) = fs::read_dir(root) else {
            return;
        };
        let mut paths = files
            .take(512)
            .flatten()
            .map(|f| f.path())
            .collect::<Vec<_>>();
        paths.sort();
        let start = entries.len();
        for mut path in paths {
            if entries.len() - start >= MAX_ITEMS {
                break;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let id = match source {
                Source::Local => name.strip_suffix(".zip"),
                Source::Codex => Some(name),
                Source::Legacy => name.strip_prefix("codex."),
            };
            let Some(id) = id.filter(|s| valid_id(s)).map(str::to_owned) else {
                continue;
            };
            if source == Source::Legacy {
                if !plain(&path, true) {
                    continue;
                }
                let Ok(versions) = fs::read_dir(&path) else {
                    continue;
                };
                let Some(version) = versions
                    .take(32)
                    .flatten()
                    .map(|v| v.path())
                    .filter(|p| plain(p, true) && plain(&p.join("pet.json"), false))
                    .max()
                else {
                    continue;
                };
                path = version;
            }
            if let Ok(pack) = read_pack(&path, source, false)
                && pack.manifest.id == id
            {
                entries.push(Entry {
                    name: pack.manifest.display_name,
                    source,
                    key: source.key(&id),
                    path,
                });
            }
        }
    }

    pub fn import(&self, path: &Path, confirm: impl FnOnce() -> bool) -> Result<Option<Selection>> {
        let pack = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            Pack::archive(open(path, 25 * MB)?, true)?
        } else if path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("pet.json"))
        {
            Pack::from_folder(path.parent().context("Missing folder")?, true)?
        } else {
            bail!("请选择 Codex ZIP 或 pet.json / Select a Codex ZIP or pet.json")
        };
        let sheet = pack.decode()?;
        let id = &pack.manifest.id;
        if self.packs().join(format!("{id}.zip")).try_exists()? && !confirm() {
            return Ok(None);
        }
        pack.save(&self.packs())?;
        Ok(Some(Selection {
            sheet: Some(Box::new(sheet)),
            key: Source::Local.key(id),
        }))
    }

    pub fn save(&self, key: &str) -> Result<()> {
        let mut tmp = NamedTempFile::new_in(&self.local)?;
        tmp.write_all(key.as_bytes())?;
        tmp.as_file().sync_all()?;
        tmp.persist(self.local.join(SELECT))?;
        Ok(())
    }

    pub fn restore(&self) -> Result<Option<Selection>> {
        let path = self.local.join(SELECT);
        if !path.try_exists()? {
            return Ok(None);
        }
        let key = String::from_utf8(limited(open(&path, 128)?, 128)?)?;
        if key == "mikan" {
            return Ok(None);
        }
        if let Some(id) = key.strip_prefix("local:").filter(|id| valid_id(id)) {
            let folder = self.packs();
            ensure!(plain(&folder, true), "Invalid storage");
            let pack = read_pack(&folder.join(format!("{id}.zip")), Source::Local, true)?;
            ensure!(pack.manifest.id == id, "Pet identity changed");
            return Ok(Some(Selection {
                key,
                sheet: Some(Box::new(pack.decode()?)),
            }));
        }
        self.scan()
            .into_iter()
            .find(|p| p.key == key)
            .context("找不到上次的宠物 / Previous pet unavailable")?
            .load()
            .map(Some)
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        let id = key
            .strip_prefix("local:")
            .filter(|s| valid_id(s))
            .context("只允许移除本地导入 / Read-only pet")?;
        let root = self.packs();
        ensure!(plain(&root, true), "Invalid storage");
        let path = root.join(format!("{id}.zip"));
        ensure!(plain(&path, false), "Invalid file");
        fs::remove_file(path)?;
        Ok(())
    }
}
