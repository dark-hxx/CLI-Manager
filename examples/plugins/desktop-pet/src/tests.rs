use super::{
    catalog::Catalog,
    sheet::{Activity, Sheet},
    sprite::Mood,
};
use anyhow::Result;
use image_webp::{ColorType, WebPEncoder};
use serde_json::json;
use std::{fs, io::Write, path::Path};
use zip::{ZipWriter, write::SimpleFileOptions};

fn manifest(v: u32) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "id":"test-pet","displayName":"测试宠物","spritesheetPath":"art/test.webp",
        "spriteVersionNumber":v, "kind":"creature"
    }))
    .unwrap()
}

fn raster(rows: usize) -> Result<Vec<u8>> {
    let mut src = vec![0u8; 1536 * 208 * rows * 4];
    // Synthetic pixels only: an asymmetric region, transparent margins and distinct rows.
    for row in 0..rows {
        for frame in 0..8 {
            for y in 50..90 {
                for x in 21..41 {
                    let offset = 4 * ((row * 208 + y) * 1536 + frame * 192 + x);
                    src[offset..offset + 4].copy_from_slice(&[
                        row as u8 * 20,
                        frame as u8 * 20,
                        100,
                        128,
                    ]);
                }
            }
        }
    }
    let mut bytes = Vec::new();
    WebPEncoder::new(&mut bytes).encode(&src, 1536, 208 * rows as u32, ColorType::Rgba8)?;
    Ok(bytes)
}

fn zip(path: &Path, items: &[(&str, &[u8])]) -> Result<()> {
    let mut writer = ZipWriter::new(fs::File::create(path)?);
    for (name, data) in items {
        writer.start_file(*name, SimpleFileOptions::default())?;
        writer.write_all(data)?;
    }
    writer.finish()?;
    Ok(())
}

#[test]
fn v2_sprite_mapping_frame_rate_padding_and_alpha() -> Result<()> {
    let bytes = raster(11)?;
    assert!(Sheet::decode(&bytes, 1).is_err());
    let s = Sheet::decode(&bytes, 2)?;
    for (state, row, frames) in [
        (Activity::Idle, 0, 6),
        (Activity::Working, 7, 6),
        (Activity::Waiting, 6, 6),
        (Activity::Success, 8, 6),
        (Activity::Error, 5, 8),
    ] {
        let first = s.cell(Mood::Idle, state, 0);
        assert_eq!(first, s.cell(Mood::Idle, state, 259));
        assert_eq!(first, s.cell(Mood::Idle, state, frames * 260));
        let next = s.cell(Mood::Idle, state, 260);
        assert_ne!(first, next);
        let image = s.render(next, 128, 112);
        assert_eq!(image[56 * 128 + 64], 0x80000a32 | (row * 10) << 16);
        assert_eq!(image[56 * 128 + 8], 0);
        assert_eq!(image[64], 0);
    }
    assert_eq!(
        s.cell(Mood::Asleep, Activity::Working, 0),
        s.cell(Mood::Idle, Activity::Idle, 0)
    );
    Ok(())
}

#[test]
fn read_only_discovery_import_replace_restart_and_remove() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let catalog = Catalog::new(home.to_owned(), Some(home.to_owned()));
    let data = raster(9)?;
    let json = manifest(1);
    let codex = home.join(".codex/pets/test-pet");
    for folder in [
        &codex,
        &home.join(".cli-manager/pets/installed/codex.test-pet/1.0.0"),
    ] {
        fs::create_dir_all(folder.join("art"))?;
        fs::write(folder.join("pet.json"), &json)?;
        fs::write(folder.join("art/test.webp"), &data)?;
    }
    let zipfile = home.join("download.zip");
    zip(
        &zipfile,
        &[("folder/pet.json", &json), ("folder/art/test.webp", &data)],
    )?;
    let pet = catalog.import(&zipfile, || panic!())?.unwrap();
    assert_eq!(pet.key, "local:test-pet");
    assert!(pet.sheet.is_some());
    catalog.save(&pet.key)?;
    assert_eq!(catalog.restore()?.unwrap().key, pet.key);
    let entries = catalog.scan();
    assert_eq!(
        entries.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(),
        ["local:test-pet", "codex:test-pet", "cli:test-pet"]
    );
    for e in &entries[1..] {
        assert!(catalog.remove(&e.key).is_err());
        assert!(e.load()?.sheet.is_some());
    }
    assert!(catalog.import(&codex.join("pet.json"), || false)?.is_none());
    assert!(catalog.import(&codex.join("pet.json"), || true)?.is_some());
    zip(&zipfile, &[("pet.json", &json), ("art/test.webp", b"bad")])?;
    assert!(catalog.import(&zipfile, || true).is_err());
    assert!(catalog.restore()?.unwrap().sheet.is_some());
    catalog.remove(&pet.key)?;
    catalog.save("mikan")?;
    assert!(catalog.restore()?.is_none());
    assert_eq!(fs::read(codex.join("art/test.webp"))?, data);
    Ok(())
}

#[test]
fn reject_unsafe_ambiguous_and_unsupported_inputs_before_writing() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let c = Catalog::new(root.to_owned(), None);
    let json = manifest(1);
    let path = root.join("a.zip");
    for name in [
        "../other.webp",
        "a/pet.json",
        "PET.JSON",
        "payload.exe",
        "b:ok.webp",
        "NUL.webp",
        "a/b/c/d/e.webp",
    ] {
        zip(&path, &[("pet.json", &json), (name, b"x")])?;
        assert!(c.import(&path, || true).is_err());
    }
    assert!(c.import(&root.join("other.clipet"), || true).is_err());
    assert!(c.remove("local:../folder").is_err());
    assert!(!root.join("pets").exists());
    Ok(())
}
