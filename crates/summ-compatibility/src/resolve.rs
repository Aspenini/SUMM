//! Framework resolution: picks framework releases for a game version, emulator and OS.

use std::collections::{BTreeSet, HashMap};

use summ_core::model::{FrameworkCandidate, FrameworkKind, FrameworkSelection, ResolvedSetup, SetupMode, SupportStatus};
use summ_core::{GameVersion, OsKind};

use crate::ManifestSet;
use crate::manifest::{AssetPin, FrameworkDef};

pub struct ResolveInput<'a> {
    pub game_version: GameVersion,
    pub emulator_id: &'a str,
    pub emulator_version: Option<&'a str>,
    pub os: OsKind,
    pub mode: SetupMode,
    /// Explicit choices (advanced mode). In automatic mode these override the
    /// recommendation for the listed frameworks only.
    pub selections: &'a [FrameworkSelection],
    /// Frameworks the user wants beyond the defaults (e.g. `smashline`).
    pub extra_frameworks: &'a [String],
    /// Framework ids already installed (managed or not), used to satisfy requirements.
    pub installed: &'a [String],
    pub allow_experimental: bool,
}

/// Evaluated support of one framework release.
#[derive(Clone, Debug)]
pub struct Assessment {
    pub status: SupportStatus,
    pub notes: Vec<String>,
    pub evidence: Vec<String>,
}

fn min_status(a: &SupportStatus, b: &SupportStatus) -> SupportStatus {
    if a.rank() <= b.rank() { *a } else { *b }
}

/// Assesses one framework release for the given game version, emulator and OS. Only
/// combinations listed in the compatibility manifest are rated above `Unknown`.
pub fn assess(set: &ManifestSet, framework: &str, tag: &str, game: GameVersion, emulator: &str, os: OsKind) -> Assessment {
    let game_s = game.to_string();
    let mut best: Option<Assessment> = None;
    for e in &set.compatibility.entries {
        if e.framework != framework || !e.versions.iter().any(|v| v == tag) || !e.game_versions.contains(&game_s) {
            continue;
        }
        let mut notes = e.notes.clone();
        notes.extend(e.known_issues.iter().map(|i| format!("Known issue: {i}")));
        let mut evidence = e.evidence.clone();
        let status = if !e.platforms.contains(&os) {
            notes.push(format!("Not listed as supported on {}.", os.as_str()));
            SupportStatus::Unknown
        } else {
            match e.emulators.iter().find(|x| x.id == emulator && x.platforms.contains(&os)) {
                Some(emu) => {
                    notes.extend(emu.notes.iter().cloned());
                    evidence.extend(emu.evidence.iter().cloned());
                    min_status(&e.status, &emu.status)
                }
                None => {
                    notes.push(format!("No information about this release on {emulator} for {}.", os.as_str()));
                    min_status(&e.status, &SupportStatus::Unknown)
                }
            }
        };
        let a = Assessment { status, notes, evidence };
        if best.as_ref().is_none_or(|b| a.status.rank() > b.status.rank()) {
            best = Some(a);
        }
    }
    best.unwrap_or_else(|| Assessment {
        status: SupportStatus::Unknown,
        notes: vec![format!("No compatibility information for {framework} {tag} with game version {game}.")],
        evidence: Vec::new(),
    })
}

fn candidate(def: &FrameworkDef, pin: &AssetPin, a: Assessment, recommended: bool) -> FrameworkCandidate {
    FrameworkCandidate {
        framework_id: def.id.clone(),
        name: def.name.clone(),
        kind: def.kind,
        version: pin.tag.clone(),
        status: a.status,
        recommended,
        notes: a.notes,
        evidence: a.evidence,
        asset_name: pin.asset.clone(),
        asset_url: def.download_url(&pin.tag, &pin.asset),
        sha256: pin.sha256.clone(),
        size: pin.size,
        release_url: pin.release_url.clone(),
    }
}

/// Best release of `def` for this configuration: highest status, then newest.
fn best_release(set: &ManifestSet, def: &FrameworkDef, input: &ResolveInput<'_>) -> Option<FrameworkCandidate> {
    let mut options: Vec<(Assessment, &AssetPin)> = def
        .assets
        .iter()
        .map(|p| (assess(set, &def.id, &p.tag, input.game_version, input.emulator_id, input.os), p))
        .filter(|(a, _)| a.status != SupportStatus::Incompatible && a.status != SupportStatus::Unknown)
        .collect();
    // A release without a pinned checksum cannot be installed, so it only wins when nothing
    // pinned is documented.
    options.sort_by(|(a, pa), (b, pb)| {
        pb.sha256.is_some()
            .cmp(&pa.sha256.is_some())
            .then(b.status.rank().cmp(&a.status.rank()))
            .then(pb.published.cmp(&pa.published))
    });
    options.into_iter().next().map(|(a, p)| candidate(def, p, a, true))
}

pub fn resolve(set: &ManifestSet, input: &ResolveInput<'_>) -> ResolvedSetup {
    let mut warnings = Vec::new();
    let mut blocking = Vec::new();
    let game_s = input.game_version.to_string();

    if !set.compatibility.game.known_versions.contains(&game_s) {
        warnings.push(format!("Game version {game_s} is not a known Smash Ultimate update."));
    }
    if let Ok(latest) = set.compatibility.game.latest.parse::<GameVersion>() {
        if input.game_version < latest {
            warnings.push(format!(
                "Smash Ultimate {latest} is the latest update. Most current mods and framework releases target it."
            ));
        }
    }

    // Start from the recommendation, then apply explicit selections.
    let mut chosen: Vec<(String, String)> = Vec::new();
    if input.mode == SetupMode::Automatic {
        match set
            .compatibility
            .recommendations
            .iter()
            .find(|r| r.game_version == game_s && r.emulator == input.emulator_id)
        {
            Some(r) => {
                for c in &r.components {
                    // Swap an unpinned recommendation for the best pinned, documented release.
                    let pinned = set.framework(&c.framework).and_then(|d| d.pin(&c.version)).is_some_and(|p| p.sha256.is_some());
                    let version = if pinned {
                        c.version.clone()
                    } else {
                        set.framework(&c.framework)
                            .and_then(|d| best_release(set, d, input))
                            .filter(|b| b.sha256.is_some())
                            .map(|b| b.version)
                            .unwrap_or_else(|| c.version.clone())
                    };
                    chosen.push((c.framework.clone(), version));
                }
                warnings.extend(r.notes.iter().cloned());
            }
            None => {
                // No curated recommendation: pick the best documented release of ARCropolis and
                // a loader that satisfies it.
                if let Some(def) = set.framework("arcropolis") {
                    if let Some(c) = best_release(set, def, input) {
                        chosen.push((c.framework_id.clone(), c.version.clone()));
                    }
                }
            }
        }
    }
    for s in input.selections {
        chosen.retain(|(fw, _)| fw != &s.framework_id);
        chosen.push((s.framework_id.clone(), s.version.clone()));
    }
    for extra in input.extra_frameworks {
        if chosen.iter().any(|(fw, _)| fw == extra) {
            continue;
        }
        match set.framework(extra).and_then(|d| best_release(set, d, input)) {
            Some(c) => chosen.push((c.framework_id, c.version)),
            None => blocking.push(format!("No release of {extra} is known to support game version {game_s}.")),
        }
    }

    // Add a loader when a chosen plugin needs one and none is selected or installed.
    let chosen_ids: BTreeSet<String> = chosen.iter().map(|(f, _)| f.clone()).collect();
    let mut needs: Vec<Vec<String>> = Vec::new();
    for (fw, tag) in &chosen {
        let Some(def) = set.framework(fw) else { continue };
        let mut groups: Vec<Vec<String>> = def.requires.iter().map(|g| g.any_of.clone()).collect();
        for e in &set.compatibility.entries {
            if &e.framework == fw && e.versions.contains(tag) && e.game_versions.contains(&game_s) {
                groups.extend(e.requires.iter().map(|g| g.any_of.clone()));
            }
        }
        needs.extend(groups);
    }
    for group in &needs {
        let satisfied = group.iter().any(|id| chosen_ids.contains(id) || input.installed.contains(id));
        if satisfied {
            continue;
        }
        // Pick the best-rated option of the group.
        let mut best: Option<FrameworkCandidate> = None;
        for id in group {
            if let Some(c) = set.framework(id).and_then(|d| best_release(set, d, input)) {
                if best.as_ref().is_none_or(|b| c.status.rank() > b.status.rank()) {
                    best = Some(c);
                }
            }
        }
        match best {
            Some(c) => {
                if !chosen.iter().any(|(f, _)| f == &c.framework_id) {
                    chosen.push((c.framework_id, c.version));
                }
            }
            None => blocking.push(format!("Requires one of: {}.", group.join(", "))),
        }
    }

    // Build candidates and check constraints.
    let mut selections = Vec::new();
    for (fw, tag) in &chosen {
        let Some(def) = set.framework(fw) else {
            blocking.push(format!("Unknown framework {fw}."));
            continue;
        };
        let Some(pin) = def.pin(tag) else {
            blocking.push(format!("{} {tag} is not a known release.", def.name));
            continue;
        };
        let a = assess(set, fw, tag, input.game_version, input.emulator_id, input.os);
        match a.status {
            SupportStatus::Incompatible => {
                blocking.push(format!("{} {tag} is incompatible with this configuration.", def.name));
            }
            SupportStatus::Unknown => {
                warnings.push(format!("{} {tag}: compatibility with game {game_s} on {} is unknown.", def.name, input.emulator_id));
                if input.mode == SetupMode::Automatic {
                    blocking.push(format!("Automatic mode only installs documented releases; {} {tag} is undocumented.", def.name));
                }
            }
            SupportStatus::Experimental => {
                warnings.push(format!("{} {tag} is experimental for this configuration.", def.name));
                if input.mode == SetupMode::Advanced && !input.allow_experimental {
                    blocking.push(format!(
                        "{} {tag} is experimental; enable experimental configurations in settings to install it.",
                        def.name
                    ));
                }
            }
            _ => {}
        }
        if pin.sha256.is_none() {
            blocking.push(format!(
                "{} {tag} has no pinned checksum in the compatibility manifest, so SUMM cannot verify it and will not install it. \
                 Update the manifest (Settings) or choose another release.",
                def.name
            ));
        }
        selections.push(candidate(def, pin, a, true));
    }

    // Mutually exclusive components (loaders).
    let selected: Vec<&str> = selections.iter().map(|c| c.framework_id.as_str()).collect();
    for c in &selections {
        if let Some(def) = set.framework(&c.framework_id) {
            for other in &def.conflicts {
                if selected.contains(&other.as_str()) && c.framework_id < *other {
                    blocking.push(format!("{} and {} cannot be installed together.", def.name, other));
                }
            }
        }
    }
    let loaders = selections.iter().filter(|c| c.kind == FrameworkKind::Loader).count();
    if loaders > 1 {
        blocking.push("Only one plugin loader (Skyline or Ozone) can be installed.".into());
    }

    if !selections.iter().any(|c| c.framework_id == "arcropolis") && !input.installed.iter().any(|i| i == "arcropolis") {
        warnings.push("ARCropolis is not selected; ARCropolis-based mods will not load.".into());
    }

    // Alternatives for advanced mode: every pinned release of every framework.
    let mut alternatives = Vec::new();
    let selected_map: HashMap<&str, &str> =
        selections.iter().map(|c| (c.framework_id.as_str(), c.version.as_str())).collect();
    for def in &set.frameworks.frameworks {
        for pin in &def.assets {
            if selected_map.get(def.id.as_str()) == Some(&pin.tag.as_str()) {
                continue;
            }
            let a = assess(set, &def.id, &pin.tag, input.game_version, input.emulator_id, input.os);
            alternatives.push(candidate(def, pin, a, false));
        }
    }
    alternatives.sort_by(|a, b| {
        a.framework_id
            .cmp(&b.framework_id)
            .then(b.status.rank().cmp(&a.status.rank()))
            .then(b.version.cmp(&a.version))
    });

    ResolvedSetup {
        game_version: game_s,
        emulator_backend: input.emulator_id.to_string(),
        emulator_version: input.emulator_version.map(str::to_string),
        os: input.os,
        selections,
        alternatives,
        warnings,
        blocking_issues: blocking,
        manifest_revision: set.compatibility.revision,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input<'a>(game: &str, os: OsKind, mode: SetupMode, sel: &'a [FrameworkSelection], extra: &'a [String]) -> ResolveInput<'a> {
        ResolveInput {
            game_version: game.parse().unwrap(),
            emulator_id: "eden",
            emulator_version: Some("v0.2.1"),
            os,
            mode,
            selections: sel,
            extra_frameworks: extra,
            installed: &[],
            allow_experimental: false,
        }
    }

    #[test]
    fn automatic_uses_recommendation_for_latest_game() {
        let set = ManifestSet::bundled().unwrap();
        let r = resolve(&set, &input("13.0.5", OsKind::Windows, SetupMode::Automatic, &[], &[]));
        assert!(r.blocking_issues.is_empty(), "{:?}", r.blocking_issues);
        let ids: Vec<_> = r.selections.iter().map(|c| (c.framework_id.as_str(), c.version.as_str())).collect();
        assert!(ids.contains(&("arcropolis", "v4.1.4")));
        assert!(ids.contains(&("skyline", "beta")));
        assert!(r.selections.iter().all(|c| c.sha256.is_some()));
    }

    #[test]
    fn never_offers_newer_arcropolis_for_older_game() {
        let set = ManifestSet::bundled().unwrap();
        let r = resolve(&set, &input("13.0.3", OsKind::Windows, SetupMode::Automatic, &[], &[]));
        let arc = r.selections.iter().find(|c| c.framework_id == "arcropolis").unwrap();
        assert_eq!(arc.version, "v4.0.6");
        assert!(r.blocking_issues.is_empty(), "{:?}", r.blocking_issues);
        let newer = assess(&set, "arcropolis", "v4.1.4", "13.0.3".parse().unwrap(), "eden", OsKind::Windows);
        assert_eq!(newer.status, SupportStatus::Unknown);
    }

    #[test]
    fn smashline_2_pulls_in_ozone_and_conflicts_with_skyline() {
        let set = ManifestSet::bundled().unwrap();
        let sel = [
            FrameworkSelection { framework_id: "smashline".into(), version: "v2.0.1".into() },
            FrameworkSelection { framework_id: "skyline".into(), version: "beta".into() },
            FrameworkSelection { framework_id: "ozone".into(), version: "1.1.3".into() },
        ];
        let r = resolve(&set, &ResolveInput { allow_experimental: true, ..input("13.0.5", OsKind::Linux, SetupMode::Advanced, &sel, &[]) });
        assert!(r.blocking_issues.iter().any(|b| b.contains("one plugin loader") || b.contains("cannot be installed together")));
    }

    #[test]
    fn advanced_mode_requires_opt_in_for_experimental() {
        let set = ManifestSet::bundled().unwrap();
        let sel = [FrameworkSelection { framework_id: "ozone".into(), version: "1.1.3".into() }];
        let r = resolve(&set, &input("13.0.5", OsKind::Windows, SetupMode::Advanced, &sel, &[]));
        assert!(r.blocking_issues.iter().any(|b| b.contains("experimental")), "{:?}", r.blocking_issues);
    }

    #[test]
    fn prefers_pinned_releases_and_blocks_when_none_is_pinned() {
        let unpin = |set: &mut ManifestSet, tags: &[&str]| {
            let arc = set.frameworks.frameworks.iter_mut().find(|f| f.id == "arcropolis").unwrap();
            for p in arc.assets.iter_mut().filter(|p| tags.contains(&p.tag.as_str())) {
                p.sha256 = None;
            }
        };
        // The recommended release lost its checksum: automatic mode swaps in the best pinned,
        // documented one for the same game version.
        let mut set = ManifestSet::bundled().unwrap();
        unpin(&mut set, &["v4.0.6"]);
        let r = resolve(&set, &input("13.0.3", OsKind::Windows, SetupMode::Automatic, &[], &[]));
        let arc = r.selections.iter().find(|c| c.framework_id == "arcropolis").unwrap();
        assert_eq!(arc.version, "v4.0.5");
        assert!(r.blocking_issues.is_empty(), "{:?}", r.blocking_issues);

        // Nothing documented is pinned: setup says so instead of failing during installation.
        let mut set = ManifestSet::bundled().unwrap();
        unpin(&mut set, &["v4.0.6", "v4.0.5", "v4.0.4", "v4.0.3"]);
        let r = resolve(&set, &input("13.0.3", OsKind::Windows, SetupMode::Automatic, &[], &[]));
        assert!(r.blocking_issues.iter().any(|b| b.contains("no pinned checksum")), "{:?}", r.blocking_issues);
    }
}
