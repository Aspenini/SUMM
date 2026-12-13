//! Structural validation. Remote manifests must pass the same checks as bundled ones
//! before SUMM uses them.

use std::collections::HashSet;

use summ_core::{GameVersion, Result, SMASH_CONTENTS_DIR, StoragePath, SummError};

use crate::manifest::*;

pub const SUPPORTED_SCHEMA: u32 = 1;

fn fail(msg: impl Into<String>) -> SummError {
    SummError::Manifest(msg.into())
}

fn check_https(url: &str, allowed_hosts: &[&str], what: &str) -> Result<()> {
    let parsed = url::Url::parse(url).map_err(|e| fail(format!("{what}: invalid URL {url:?}: {e}")))?;
    if parsed.scheme() != "https" {
        return Err(fail(format!("{what}: {url:?} is not https")));
    }
    if !allowed_hosts.is_empty() {
        let host = parsed.host_str().unwrap_or_default();
        if !allowed_hosts.iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))) {
            return Err(fail(format!("{what}: host {host:?} is not an allowed source")));
        }
    }
    Ok(())
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn validate_frameworks(m: &FrameworksManifest) -> Result<()> {
    if m.schema_version != SUPPORTED_SCHEMA {
        return Err(fail(format!("frameworks.json schema {} is not supported", m.schema_version)));
    }
    if m.revision == 0 {
        return Err(fail("frameworks.json revision must be positive"));
    }
    let repo_re = regex::Regex::new(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$").expect("static regex");
    let ids: HashSet<&str> = m.frameworks.iter().map(|f| f.id.as_str()).collect();
    if ids.len() != m.frameworks.len() {
        return Err(fail("duplicate framework ids"));
    }
    let smash_dir = StoragePath::parse(SMASH_CONTENTS_DIR)?;
    for f in &m.frameworks {
        let ctx = format!("framework {}", f.id);
        if f.id.is_empty() || !f.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
            return Err(fail(format!("{ctx}: invalid id")));
        }
        if !repo_re.is_match(&f.repository) {
            return Err(fail(format!("{ctx}: invalid repository {:?}", f.repository)));
        }
        check_https(&f.homepage, &[], &ctx)?;
        regex::Regex::new(&f.asset_pattern).map_err(|e| fail(format!("{ctx}: bad asset_pattern: {e}")))?;
        if f.install_rules.is_empty() {
            return Err(fail(format!("{ctx}: no install rules")));
        }
        for r in &f.install_rules {
            if r.pattern.trim().is_empty() {
                return Err(fail(format!("{ctx}: empty rule pattern")));
            }
            let dest = StoragePath::parse(&r.dest).map_err(|e| fail(format!("{ctx}: {e}")))?;
            // Frameworks may only write into Smash's LayeredFS directory.
            if !dest.starts_with(&smash_dir) || dest == smash_dir {
                return Err(fail(format!("{ctx}: destination {} is outside {SMASH_CONTENTS_DIR}", r.dest)));
            }
        }
        for d in &f.detect_files {
            StoragePath::parse(d).map_err(|e| fail(format!("{ctx}: {e}")))?;
        }
        for c in &f.conflicts {
            if !ids.contains(c.as_str()) {
                return Err(fail(format!("{ctx}: conflicts with unknown framework {c}")));
            }
        }
        for g in &f.requires {
            for id in &g.any_of {
                if !ids.contains(id.as_str()) {
                    return Err(fail(format!("{ctx}: requires unknown framework {id}")));
                }
            }
        }
        let mut tags = HashSet::new();
        for a in &f.assets {
            if !tags.insert(a.tag.as_str()) {
                return Err(fail(format!("{ctx}: duplicate asset tag {}", a.tag)));
            }
            if let Some(h) = &a.sha256 {
                if !is_sha256(h) {
                    return Err(fail(format!("{ctx}: {} has an invalid sha256", a.tag)));
                }
            }
            if a.asset.contains('/') || a.asset.contains('\\') || a.asset.is_empty() {
                return Err(fail(format!("{ctx}: {} has an invalid asset name", a.tag)));
            }
            check_https(&a.release_url, &["github.com"], &ctx)?;
        }
    }
    Ok(())
}

pub fn validate_compatibility(m: &CompatibilityManifest, fw: &FrameworksManifest) -> Result<()> {
    if m.schema_version != SUPPORTED_SCHEMA {
        return Err(fail(format!("compatibility.json schema {} is not supported", m.schema_version)));
    }
    if m.revision == 0 {
        return Err(fail("compatibility.json revision must be positive"));
    }
    if m.game.title_id != summ_core::SMASH_TITLE_ID_HEX {
        return Err(fail("compatibility.json is not for Super Smash Bros. Ultimate"));
    }
    for v in m.game.known_versions.iter().chain(std::iter::once(&m.game.latest)) {
        v.parse::<GameVersion>().map_err(|e| fail(format!("game version {v}: {e}")))?;
    }
    let mut ids = HashSet::new();
    for e in &m.entries {
        let ctx = format!("compatibility entry {}", e.id);
        if !ids.insert(e.id.as_str()) {
            return Err(fail(format!("{ctx}: duplicate id")));
        }
        let Some(def) = fw.frameworks.iter().find(|f| f.id == e.framework) else {
            return Err(fail(format!("{ctx}: unknown framework {}", e.framework)));
        };
        if e.versions.is_empty() || e.game_versions.is_empty() {
            return Err(fail(format!("{ctx}: versions and game_versions must be listed explicitly")));
        }
        for v in &e.versions {
            if def.pin(v).is_none() {
                return Err(fail(format!("{ctx}: {} {v} has no pinned asset in frameworks.json", def.id)));
            }
        }
        for g in &e.game_versions {
            g.parse::<GameVersion>().map_err(|err| fail(format!("{ctx}: {err}")))?;
        }
        for u in &e.evidence {
            check_https(u, &[], &ctx)?;
        }
        for emu in &e.emulators {
            for u in &emu.evidence {
                check_https(u, &[], &ctx)?;
            }
        }
        for g in &e.requires {
            for id in &g.any_of {
                if !fw.frameworks.iter().any(|f| &f.id == id) {
                    return Err(fail(format!("{ctx}: requires unknown framework {id}")));
                }
            }
        }
    }
    for r in &m.recommendations {
        r.game_version.parse::<GameVersion>().map_err(|e| fail(format!("recommendation: {e}")))?;
        for c in &r.components {
            let def = fw
                .frameworks
                .iter()
                .find(|f| f.id == c.framework)
                .ok_or_else(|| fail(format!("recommendation references unknown framework {}", c.framework)))?;
            if def.pin(&c.version).is_none() {
                return Err(fail(format!("recommendation references unpinned {} {}", c.framework, c.version)));
            }
        }
    }
    Ok(())
}

pub fn validate_emulators(m: &EmulatorsManifest) -> Result<()> {
    if m.schema_version != SUPPORTED_SCHEMA {
        return Err(fail(format!("emulators.json schema {} is not supported", m.schema_version)));
    }
    let pkg_re = regex::Regex::new(r"^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+$").expect("static regex");
    let mut ids = HashSet::new();
    for e in &m.emulators {
        if !ids.insert(e.id.as_str()) {
            return Err(fail(format!("duplicate emulator id {}", e.id)));
        }
        check_https(&e.homepage, &[], &e.id)?;
        if let Some(d) = &e.desktop {
            for p in [&d.config_file, &d.log_file, &d.game_list_cache] {
                StoragePath::parse(p).map_err(|err| fail(format!("{}: {err}", e.id)))?;
            }
        }
        if let Some(a) = &e.android {
            for p in &a.packages {
                if !pkg_re.is_match(&p.package) {
                    return Err(fail(format!("{}: invalid package {}", e.id, p.package)));
                }
            }
            StoragePath::parse(&a.sdmc_subpath).map_err(|err| fail(format!("{}: {err}", e.id)))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BUNDLED_COMPATIBILITY, BUNDLED_FRAMEWORKS};

    #[test]
    fn rejects_rules_outside_smash_directory() {
        let mut fw: FrameworksManifest = serde_json::from_str(BUNDLED_FRAMEWORKS).unwrap();
        fw.frameworks[0].install_rules[0].dest = "ultimate/../../evil".into();
        assert!(validate_frameworks(&fw).is_err());
        let mut fw: FrameworksManifest = serde_json::from_str(BUNDLED_FRAMEWORKS).unwrap();
        fw.frameworks[0].install_rules[0].dest = "Nintendo/Contents/x".into();
        assert!(validate_frameworks(&fw).is_err());
    }

    #[test]
    fn rejects_unpinned_versions_and_foreign_hosts() {
        let fw: FrameworksManifest = serde_json::from_str(BUNDLED_FRAMEWORKS).unwrap();
        let mut c: CompatibilityManifest = serde_json::from_str(BUNDLED_COMPATIBILITY).unwrap();
        c.entries[0].versions.push("v99.0.0".into());
        assert!(validate_compatibility(&c, &fw).is_err());

        let mut fw2 = fw.clone();
        fw2.frameworks[0].assets[0].release_url = "https://evil.example/x".into();
        assert!(validate_frameworks(&fw2).is_err());
    }
}
