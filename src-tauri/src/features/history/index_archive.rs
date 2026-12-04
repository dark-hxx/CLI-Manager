//! Last-resort statistics for unavailable sources on upgrading from v18. Scan
//! the immutable archive once per request, never retaining all its event arrays.
use super::{history_index_cache_file, HistoryIndexEntry, HistoryRoots, V18_ARCHIVE_FILE};
use serde::de::{self, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::{fmt, fs::File, io::BufReader, path::Path};

type Consume<'a> = &'a mut dyn FnMut(HistoryIndexEntry) -> Result<(), String>;

struct Entries<'a>(Consume<'a>);

impl<'de> DeserializeSeed<'de> for Entries<'_> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_seq(self)
    }
}
impl<'de> Visitor<'de> for Entries<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("v18 history index entries")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while let Some(entry) = seq.next_element()? {
            (self.0)(entry).map_err(de::Error::custom)?;
        }
        Ok(())
    }
}

struct Archive<'a> {
    roots_key: &'a str,
    consume: Consume<'a>,
}
impl<'de> Visitor<'de> for Archive<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("an original v18 index for the requested roots")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let (mut version, mut roots, mut seen_entries) = (None, None, false);
        while let Some(key) = map.next_key::<String>()? {
            match key.as_str() {
                "version" if version.is_none() => version = Some(map.next_value::<u32>()?),
                "roots_key" if roots.is_none() => roots = Some(map.next_value::<String>()?),
                "entries"
                    if !seen_entries
                        && version == Some(18)
                        && roots.as_deref() == Some(self.roots_key) =>
                {
                    map.next_value_seed(Entries(self.consume))?;
                    seen_entries = true;
                }
                "entries" | "version" | "roots_key" => {
                    return Err(de::Error::custom("invalid archive header"))
                }
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        if seen_entries {
            Ok(())
        } else {
            Err(de::Error::missing_field("entries"))
        }
    }
}

fn visit_at(path: &Path, roots_key: &str, consume: Consume<'_>) -> Result<(), String> {
    let file = File::open(path).map_err(|_| "history_index_source_unavailable".to_owned())?;
    let mut de = serde_json::Deserializer::from_reader(BufReader::new(file));
    // The v18 writer always emitted version and roots before entries. Fail closed
    // on an unknown header or a truncated archive; the caller discards partial results.
    (&mut de)
        .deserialize_map(Archive { roots_key, consume })
        .and_then(|()| de.end())
        .map_err(|_| "history_index_source_unavailable".to_owned())
}

pub(crate) fn visit_archived_index_entries(
    roots: &HistoryRoots,
    mut visit: impl FnMut(HistoryIndexEntry) -> Result<(), String>,
) -> Result<(), String> {
    let path = history_index_cache_file().ok_or("history_index_source_unavailable")?;
    visit_at(
        &path.with_file_name(V18_ARCHIVE_FILE),
        &roots.cache_key(),
        &mut visit,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_requires_original_version_and_roots_and_complete_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(V18_ARCHIVE_FILE);
        for (text, ok) in [
            (r#"{"version":18,"roots_key":"r","entries":[]}"#, true),
            (r#"{"version":18,"roots_key":"other","entries":[]}"#, false),
            (r#"{"version":19,"roots_key":"r","entries":[]}"#, false),
            (r#"{"version":18,"roots_key":"r","entries":[]"#, false),
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(visit_at(&path, "r", &mut |_| panic!()).is_ok(), ok);
        }
    }
}
