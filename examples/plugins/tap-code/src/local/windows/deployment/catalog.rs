//! Public release metadata is discovery, never permission to install.
use super::*;
use std::cmp::Ordering;

pub(crate) const FORK: &str = "GAMPA228/tapcode";
pub(crate) const OFFICIAL: &str = REPOSITORY;

#[derive(Clone, Debug)]
pub(crate) struct Offer {
    pub version: String,
    pub notes: String,
    pub size: Option<u64>,
    pub source: Option<Source>,
}

// The suffix in -fardock.82a5e71 is a git revision, not an ordered build number.
fn rank(version: &str) -> Option<(Vec<u64>, u8, Option<u64>)> {
    let (base, fork) = version
        .split_once("-fardock.")
        .map_or((version, None), |(v, f)| (v, Some(f)));
    let (line, numbers) = if let Some(n) = base.strip_prefix("pre-") {
        (1, n)
    } else if let Some(n) = base.strip_prefix("dev-") {
        (0, n)
    } else {
        (2, base.strip_prefix('v').unwrap_or(base))
    };
    let mut n = numbers
        .split('.')
        .map(|x| {
            if x.is_empty() || !x.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            x.parse::<u64>().ok()
        })
        .collect::<Option<Vec<_>>>()?;
    if !(2..=4).contains(&n.len()) {
        return None;
    }
    n.resize(4, 0);
    // Only an explicit build.N or a short numeric sequence is sortable.
    let build = match fork {
        None => Some(0),
        Some(f) => f
            .strip_prefix("build.")
            .or_else(|| (f.len() < 7).then_some(f))
            .and_then(|s| s.parse().ok()),
    };
    Some((n, line, build))
}

pub(crate) fn compare(a: &str, b: &str) -> Option<Ordering> {
    if a == b {
        return Some(Ordering::Equal);
    }
    if a.contains("-fardock.") != b.contains("-fardock.") {
        return None;
    }
    let (av, al, ab) = rank(a)?;
    let (bv, bl, bb) = rank(b)?;
    let order = (av, al).cmp(&(bv, bl));
    if order == Ordering::Equal {
        Some(ab?.cmp(&bb?))
    } else {
        Some(order)
    }
}

pub(crate) fn parse(rows: &Value, repo: &str, first_install: bool) -> Result<Vec<Offer>> {
    ensure!(Source::valid_repository(repo), "Invalid repository");
    let mut offers = Vec::new();
    for row in rows
        .as_array()
        .context("无效的版本列表 / Invalid release index")?
        .iter()
        .take(20)
    {
        if row["draft"] != false {
            continue;
        }
        let Some(v) = row["tag_name"]
            .as_str()
            .and_then(|s| s.strip_prefix("core-"))
        else {
            continue;
        };
        if !valid_version(v) || offers.iter().any(|o: &Offer| o.version == v) {
            continue;
        }
        let Some(assets) = row["assets"].as_array() else {
            continue;
        };
        let Some((name, asset)) = ["kernel", "core"].iter().find_map(|kind| {
            let name = format!("tap-code-{kind}-{v}-windows-x64.zip");
            assets.iter().find(|a| a["name"] == name).map(|a| (name, a))
        }) else {
            continue;
        };
        let size = asset["size"].as_u64();
        if size.is_some_and(|s| s == 0 || s > 128 << 20) {
            continue;
        }
        let digest = asset["digest"]
            .as_str()
            .and_then(|s| s.strip_prefix("sha256:"))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let source = Source {
            version: v.into(),
            repository: repo.into(),
            digest,
            url: format!("https://github.com/{repo}/releases/download/core-{v}/{name}"),
        };
        let valid = source.validate().is_ok()
            && (v != CURRENT || repo.eq_ignore_ascii_case(OFFICIAL) || !source.digest.is_empty());
        // A first install offers only verifiable, versioned packages. Keep the
        // full list for installed users so blocked upgrades remain explainable.
        if first_install && (!valid || rank(v).is_none()) {
            continue;
        }
        let notes = row["body"]
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        offers.push(Offer {
            version: v.into(),
            notes: crate::clean(&notes, 420),
            size,
            source: valid.then_some(source),
        });
    }
    // Keep GitHub order for incomparable revisions. Never infer release order from a hash.
    if offers.iter().all(|o| {
        offers
            .iter()
            .all(|other| compare(&o.version, &other.version).is_some())
    }) {
        offers.sort_by(|a, b| compare(&b.version, &a.version).unwrap_or(Ordering::Equal));
    }
    Ok(offers)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn order_is_numeric_and_never_infers_revision_or_cross_channel_upgrades() {
        assert_eq!(compare("pre-0.0.10", "pre-0.0.9"), Some(Ordering::Greater));
        assert_eq!(
            compare("pre-0.0.4-fardock.82a5e71", "pre-0.0.4-fardock.308cf6c"),
            None
        );
        assert_eq!(compare("pre-0.0.5", "pre-0.0.4-fardock.82a5e71"), None);
        assert_eq!(
            compare("pre-0.0.4-fardock.build.10", "pre-0.0.4-fardock.build.9"),
            Some(Ordering::Greater)
        );
        assert_eq!(compare("v1.0.0", "v1.0.0"), Some(Ordering::Equal));
    }
    #[test]
    fn compatible_windows_only_and_untrusted_assets_cannot_be_selected() -> Result<()> {
        let make = |v: &str, kind: &str, digest: &str| json!({"draft":false,"tag_name":format!("core-{v}"),"body":"First\nsecond","assets":[{"name":format!("tap-code-{kind}-{v}-windows-x64.zip"),"digest":format!("sha256:{digest}")}]});
        let hash = "a".repeat(64);
        let mut draft = make("pre-0.0.12", "core", &hash);
        draft["draft"] = true.into();
        let rows = json!([
            make("pre-0.0.8", "core", "bad"),
            make("pre-0.0.10", "kernel", &hash),
            draft,
            make(CURRENT, "core", &hash),
            make("pre-0.0.9", "core", &hash)
        ]);
        let list = parse(&rows, OFFICIAL, false)?;
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].version, "pre-0.0.10");
        assert_eq!(list[0].notes, "First second");
        assert!(
            list[0]
                .source
                .as_ref()
                .unwrap()
                .github_asset()?
                .unwrap()
                .1
                .starts_with("tap-code-kernel")
        );
        assert!(list[2].source.is_none() && list[3].source.is_none());
        assert!(parse(&json!([]), FORK, true)?.is_empty());
        Ok(())
    }
}
