//! Framework manager.
//!
//! * Only releases pinned in the framework manifest are installed, and only after the
//!   downloaded asset matches the pinned size and SHA-256.
//! * Installs, upgrades, downgrades, repairs and removals run in journaled transactions.
//! * Skyline and Ozone both provide `exefs/subsdk9`; installing one replaces the other.
//! * Manually installed frameworks are detected and reported but never claimed: SUMM only
//!   records ownership of files it wrote itself.

use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};
use summ_compatibility::{AssetFormat, FrameworkDef, ManifestSet, rule_matches};
use summ_core::model::{FrameworkKind, FrameworkStatus, InstalledState};
use summ_core::{Result, StoragePath, SummError, now_unix};
use summ_database::{Database, FrameworkRecord, OwnedFile, OwnerType};
use summ_installer::{InstallContext, REPLACED_DIR, Txn};
use summ_storage::ops;

pub fn owner_id(emulator_id: &str, framework_id: &str) -> String {
    format!("{emulator_id}:{framework_id}")
}

fn sp(s: &str) -> Result<StoragePath> {
    StoragePath::parse(s)
}

/// Reads up to `limit` bytes of a file for heuristics.
fn head(ctx: &InstallContext<'_>, p: &StoragePath, limit: u64) -> Option<Vec<u8>> {
    ops::read_to_vec(ctx.storage, p, limit).ok()
}

fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

/// Last ARCropolis version that ran, from its own config (`config/<uid>/<uid>/version`).
fn arcropolis_last_run_version(ctx: &InstallContext<'_>) -> Option<String> {
    let configs = summ_installer::arcropolis::find_user_configs(ctx.storage, &ctx.layout.arc_config_dir).ok()?;
    configs
        .iter()
        .filter_map(|c| ops::read_to_string(ctx.storage, &c.dir.join("version").ok()?, 256).ok())
        .map(|v| v.trim().trim_matches('"').to_string())
        .find(|v| !v.is_empty())
}

/// Installation state of every framework in the manifest.
pub fn status(ctx: InstallContext<'_>, set: &ManifestSet) -> Result<Vec<FrameworkStatus>> {
    let records: BTreeMap<String, FrameworkRecord> = ctx.db.list_frameworks(ctx.emulator_id)?.into_iter().map(|r| (r.framework_id.clone(), r)).collect();
    let mut out = Vec::new();
    for def in &set.frameworks.frameworks {
        let mut notes = Vec::new();
        let (state, version, files, missing) = if let Some(rec) = records.get(&def.id) {
            let owned = ctx.db.files_of(OwnerType::Framework, &owner_id(ctx.emulator_id, &def.id))?;
            let mut missing = Vec::new();
            let mut modified = false;
            for f in &owned {
                match ctx.storage.metadata(&sp(&f.path)?)? {
                    None => missing.push(f.path.clone()),
                    Some(m) if m.size != f.size => modified = true,
                    Some(_) => {}
                }
            }
            let state = if !missing.is_empty() {
                if missing.len() == owned.len() { InstalledState::NotInstalled } else { InstalledState::Partial }
            } else if modified {
                InstalledState::Modified
            } else {
                InstalledState::Managed
            };
            if state == InstalledState::Modified {
                notes.push("Files were changed outside SUMM. Repair reinstalls the recorded version.".into());
            }
            if !missing.is_empty() {
                notes.push(format!("{} file(s) are missing. Repair reinstalls them.", missing.len()));
            }
            (state, Some(rec.version.clone()), owned.iter().map(|f| f.path.clone()).collect(), missing)
        } else {
            let present: Vec<String> = def
                .detect_files
                .iter()
                .filter(|f| sp(f).ok().and_then(|p| ctx.storage.metadata(&p).ok().flatten()).is_some())
                .cloned()
                .collect();
            if present.is_empty() {
                (InstalledState::NotInstalled, None, vec![], vec![])
            } else {
                let mut version = None;
                match def.kind {
                    FrameworkKind::Loader => {
                        // Skyline and Ozone share the same file; distinguish heuristically only.
                        let bytes = head(&ctx, &sp(&present[0])?, 64 * 1024 * 1024).unwrap_or_default();
                        let looks_ozone = contains_ci(&bytes, b"ozone");
                        let claimed = (def.id == "ozone") == looks_ozone;
                        if !claimed {
                            continue_unmanaged_other(&mut out, def);
                            continue;
                        }
                        notes.push("A plugin loader was installed manually. SUMM cannot verify which release it is.".into());
                    }
                    _ => {
                        if def.id == "arcropolis" {
                            version = arcropolis_last_run_version(&ctx);
                            if let Some(v) = &version {
                                notes.push(format!("ARCropolis reported version {v} the last time the game ran."));
                            }
                        }
                        notes.push("Installed manually. SUMM leaves it alone unless you choose to replace it.".into());
                    }
                }
                (InstalledState::Unmanaged, version, present, vec![])
            }
        };
        out.push(FrameworkStatus {
            framework_id: def.id.clone(),
            name: def.name.clone(),
            kind: def.kind,
            state,
            installed_version: version,
            files,
            missing_files: missing,
            notes,
        });
    }
    Ok(out)
}

fn continue_unmanaged_other(out: &mut Vec<FrameworkStatus>, def: &FrameworkDef) {
    out.push(FrameworkStatus {
        framework_id: def.id.clone(),
        name: def.name.clone(),
        kind: def.kind,
        state: InstalledState::NotInstalled,
        installed_version: None,
        files: vec![],
        missing_files: vec![],
        notes: vec!["Another plugin loader appears to be installed manually.".into()],
    });
}

/// SHA-256 of a local file.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// A file a framework install writes.
#[derive(Clone, Debug)]
pub struct FrameworkFile {
    pub source: StoragePath,
    pub dest: StoragePath,
    pub size: u64,
}

#[derive(Clone, Debug)]
pub struct FrameworkPlan {
    pub framework_id: String,
    pub version: String,
    pub asset_sha256: String,
    pub files: Vec<FrameworkFile>,
    /// Managed frameworks that are removed first (the other loader).
    pub replaces_frameworks: Vec<String>,
    /// Destinations occupied by files SUMM did not install; moved aside when confirmed.
    pub unmanaged_replaced: Vec<String>,
    pub requires_confirmation: bool,
    pub warnings: Vec<String>,
    staged: summ_archives::StagedTree,
}

impl FrameworkPlan {
    pub fn cleanup(&self) {
        self.staged.cleanup();
    }
}

/// Verifies a downloaded asset against its manifest pin and maps it onto the SD card.
pub fn plan_install(ctx: InstallContext<'_>, set: &ManifestSet, framework_id: &str, tag: &str, asset_path: &Path, staging_dir: &Path) -> Result<FrameworkPlan> {
    let def = set.framework(framework_id).ok_or_else(|| SummError::NotFound(format!("framework {framework_id}")))?;
    let pin = def.pin(tag).ok_or_else(|| SummError::Unsupported(format!("{} {tag} is not in the framework manifest", def.name)))?;
    let size = std::fs::metadata(asset_path)?.len();
    if size != pin.size {
        return Err(SummError::Integrity(format!("{} {tag}: expected {} bytes, got {size}", def.name, pin.size)));
    }
    let sha = sha256_file(asset_path)?;
    match &pin.sha256 {
        Some(expected) if !expected.eq_ignore_ascii_case(&sha) => {
            return Err(SummError::Integrity(format!("{} {tag}: SHA-256 does not match the manifest; refusing to install", def.name)));
        }
        Some(_) => {}
        None => return Err(SummError::Integrity(format!("{} {tag} has no pinned checksum; SUMM only installs verified framework releases", def.name))),
    }

    let staged = match def.format {
        AssetFormat::Zip => summ_archives::extract(asset_path, staging_dir, &summ_archives::Limits::default(), None)?,
        AssetFormat::File => {
            std::fs::create_dir_all(staging_dir)?;
            let name = pin.asset.clone();
            std::fs::copy(asset_path, staging_dir.join(&name))?;
            let entry = summ_archives::ArchiveEntry { path: sp(&name)?, size, compressed_size: size };
            let listing = summ_archives::ArchiveListing {
                format: summ_archives::ArchiveFormat::Directory,
                entries: vec![entry.clone()],
                rejected: vec![],
                total_size: size,
                executables: vec![],
                nested_archives: vec![],
                encrypted: false,
            };
            summ_archives::StagedTree { root: staging_dir.to_path_buf(), files: vec![entry], owned: true, listing }
        }
    };

    let mut files = Vec::new();
    for rule in &def.install_rules {
        let matches: Vec<_> = staged.files.iter().filter(|e| rule_matches(&rule.pattern, e.path.as_str())).collect();
        match matches.as_slice() {
            [one] => files.push(FrameworkFile { source: one.path.clone(), dest: sp(&rule.dest)?, size: one.size }),
            [] => {
                staged.cleanup();
                return Err(SummError::Archive(format!("{} {tag}: the release does not contain {}; its layout changed", def.name, rule.pattern)));
            }
            _ => {
                staged.cleanup();
                return Err(SummError::Archive(format!("{} {tag}: {} matches several files", def.name, rule.pattern)));
            }
        }
    }

    let installed: HashSet<String> = ctx.db.list_frameworks(ctx.emulator_id)?.into_iter().map(|r| r.framework_id).collect();
    let replaces_frameworks: Vec<String> = def.conflicts.iter().filter(|c| installed.contains(*c)).cloned().collect();
    let replaced_owners: HashSet<String> = replaces_frameworks.iter().map(|f| owner_id(ctx.emulator_id, f)).chain([owner_id(ctx.emulator_id, &def.id)]).collect();
    let mut unmanaged = Vec::new();
    let mut warnings = Vec::new();
    for f in &files {
        match ctx.db.owner_of(ctx.emulator_id, f.dest.as_str())? {
            Some(o) if o.owner_type == OwnerType::Framework && replaced_owners.contains(&o.owner_id) => {}
            Some(o) if o.owner_type == OwnerType::Mod => {
                let name = ctx.db.get_mod(&o.owner_id)?.map(|m| m.name).unwrap_or(o.owner_id);
                staged.cleanup();
                return Err(SummError::Conflict(format!("{} is part of the installed mod \"{name}\". Uninstall that mod first.", f.dest)));
            }
            Some(o) => {
                staged.cleanup();
                return Err(SummError::Conflict(format!("{} belongs to {}", f.dest, o.owner_id)));
            }
            None => {
                if ctx.storage.metadata(&f.dest)?.is_some() {
                    unmanaged.push(f.dest.to_string());
                }
            }
        }
    }
    if !unmanaged.is_empty() {
        warnings.push(format!(
            "A manually installed copy exists ({}). It will be moved to {REPLACED_DIR}/ on the SD card, not deleted.",
            unmanaged.join(", ")
        ));
    }
    for r in &replaces_frameworks {
        let name = set.framework(r).map(|d| d.name.clone()).unwrap_or(r.clone());
        warnings.push(format!("{name} will be removed: {} and {name} cannot be installed together.", def.name));
    }
    Ok(FrameworkPlan {
        framework_id: def.id.clone(),
        version: tag.to_string(),
        asset_sha256: sha,
        requires_confirmation: !unmanaged.is_empty(),
        unmanaged_replaced: unmanaged,
        replaces_frameworks,
        files,
        warnings,
        staged,
    })
}

/// Executes a framework plan in one transaction.
pub fn execute_install(ctx: InstallContext<'_>, plan: &FrameworkPlan, confirmed: bool) -> Result<()> {
    if plan.requires_confirmation && !confirmed {
        return Err(SummError::Conflict("replacing a manually installed framework requires confirmation".into()));
    }
    let mut txn = Txn::begin(ctx, &format!("Install {} {}", plan.framework_id, plan.version))?;
    let replaced_root = sp(REPLACED_DIR)?.join(&txn.id)?;
    let mut dropped_files: Vec<String> = Vec::new();

    // Remove the conflicting loader and the previous version of this framework.
    for fw in plan.replaces_frameworks.iter().chain([&plan.framework_id]) {
        for f in ctx.db.files_of(OwnerType::Framework, &owner_id(ctx.emulator_id, fw))? {
            let p = sp(&f.path)?;
            if ctx.storage.metadata(&p)?.is_some() {
                txn.backup(&p)?;
            }
            dropped_files.push(f.path);
        }
    }
    let mut written = Vec::new();
    for f in &plan.files {
        if ctx.storage.metadata(&f.dest)?.is_some() {
            if plan.unmanaged_replaced.iter().any(|u| u == f.dest.as_str()) {
                txn.move_to(&f.dest, &replaced_root.join_path(&f.dest))?;
            } else {
                return Err(SummError::Conflict(format!("{} changed since the plan was made; try again", f.dest)));
            }
        }
        let mut src = std::fs::File::open(plan.staged.native_path(&f.source))?;
        let (size, sha) = txn.write_new(&f.dest, &mut src, None)?;
        if size != f.size {
            return Err(SummError::Integrity(format!("{}: wrote {size} bytes, expected {}", f.dest, f.size)));
        }
        written.push(OwnedFile {
            emulator_id: ctx.emulator_id.to_string(),
            path: f.dest.to_string(),
            owner_type: OwnerType::Framework,
            owner_id: owner_id(ctx.emulator_id, &plan.framework_id),
            size,
            sha256: sha,
            stashed: false,
        });
    }
    let record = FrameworkRecord {
        emulator_id: ctx.emulator_id.to_string(),
        framework_id: plan.framework_id.clone(),
        version: plan.version.clone(),
        installed_at: now_unix(),
        asset_sha256: Some(plan.asset_sha256.clone()),
    };
    let emu = ctx.emulator_id.to_string();
    let replaced = plan.replaces_frameworks.clone();
    txn.commit(|tx| {
        for p in &dropped_files {
            Database::delete_owned_file_tx(tx, &emu, p)?;
        }
        for fw in &replaced {
            Database::delete_framework_tx(tx, &emu, fw)?;
        }
        for f in &written {
            Database::put_owned_file_tx(tx, f)?;
        }
        Database::put_framework_tx(tx, &record)?;
        Ok(())
    })?;
    Ok(())
}

/// Removes a managed framework's files.
pub fn uninstall(ctx: InstallContext<'_>, framework_id: &str) -> Result<()> {
    let files = ctx.db.files_of(OwnerType::Framework, &owner_id(ctx.emulator_id, framework_id))?;
    if files.is_empty() && !ctx.db.list_frameworks(ctx.emulator_id)?.iter().any(|r| r.framework_id == framework_id) {
        return Err(SummError::NotFound(format!("{framework_id} is not managed by SUMM")));
    }
    let mut txn = Txn::begin(ctx, &format!("Uninstall {framework_id}"))?;
    for f in &files {
        let p = sp(&f.path)?;
        if ctx.storage.metadata(&p)?.is_some() {
            txn.backup(&p)?;
        }
    }
    let emu = ctx.emulator_id.to_string();
    txn.commit(|tx| {
        for f in &files {
            Database::delete_owned_file_tx(tx, &emu, &f.path)?;
        }
        Database::delete_framework_tx(tx, &emu, framework_id)?;
        Ok(())
    })
}

/// Framework ids that count as installed (managed or detected) for requirement checks.
pub fn installed_ids(statuses: &[FrameworkStatus]) -> Vec<String> {
    statuses
        .iter()
        .filter(|s| matches!(s.state, InstalledState::Managed | InstalledState::Unmanaged | InstalledState::Modified | InstalledState::Partial))
        .map(|s| s.framework_id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use summ_compatibility::AssetPin;
    use summ_emulators::ModLayout;
    use summ_storage::MemoryStorage;

    fn zip_with(path: &Path, files: &[(&str, &[u8])]) {
        let f = std::fs::File::create(path).unwrap();
        let mut z = zip::ZipWriter::new(f);
        for (name, data) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }

    fn pin(set: &mut ManifestSet, id: &str, tag: &str, path: &Path) {
        let def = set.frameworks.frameworks.iter_mut().find(|d| d.id == id).unwrap();
        def.assets.retain(|a| a.tag != tag);
        def.assets.push(AssetPin {
            tag: tag.into(),
            asset: def.asset_pattern.trim_start_matches('^').trim_end_matches('$').replace('\\', ""),
            size: std::fs::metadata(path).unwrap().len(),
            sha256: Some(sha256_file(path).unwrap()),
            sha256_source: None,
            published: "2026-01-01".into(),
            release_url: "https://github.com/x/y".into(),
            prerelease: false,
        });
    }

    #[test]
    fn install_switch_loader_and_uninstall() {
        let tmp = tempfile::tempdir().unwrap();
        let s = MemoryStorage::new();
        let db = Database::open_in_memory().unwrap();
        let layout = ModLayout::standard();
        let ctx = InstallContext { storage: &s, db: &db, emulator_id: "emu", layout: &layout };
        let mut set = ManifestSet::bundled().unwrap();

        let sky = tmp.path().join("skyline.zip");
        zip_with(&sky, &[("atmosphere/contents/01006a800016e000/exefs/subsdk9", b"skyline"), ("atmosphere/contents/01006a800016e000/exefs/main.npdm", b"npdm")]);
        pin(&mut set, "skyline", "test", &sky);
        let plan = plan_install(ctx, &set, "skyline", "test", &sky, &tmp.path().join("st1")).unwrap();
        assert!(!plan.requires_confirmation);
        execute_install(ctx, &plan, false).unwrap();
        plan.cleanup();
        let st = status(ctx, &set).unwrap();
        assert_eq!(st.iter().find(|s| s.framework_id == "skyline").unwrap().state, InstalledState::Managed);

        // A tampered asset is refused.
        let bad = tmp.path().join("bad.zip");
        zip_with(&bad, &[("subsdk9", b"evil"), ("main.npdm", b"npdm")]);
        assert!(plan_install(ctx, &set, "skyline", "test", &bad, &tmp.path().join("st2")).is_err());

        // Ozone replaces Skyline.
        let oz = tmp.path().join("ozone.zip");
        zip_with(&oz, &[("exefs/subsdk9", b"ozone loader"), ("exefs/main.npdm", b"npdm2")]);
        pin(&mut set, "ozone", "test", &oz);
        let plan = plan_install(ctx, &set, "ozone", "test", &oz, &tmp.path().join("st3")).unwrap();
        assert_eq!(plan.replaces_frameworks, vec!["skyline".to_string()]);
        execute_install(ctx, &plan, false).unwrap();
        assert_eq!(ops::read_to_string(&s, &sp("atmosphere/contents/01006A800016E000/exefs/subsdk9").unwrap(), 100).unwrap(), "ozone loader");
        let ids: Vec<String> = db.list_frameworks("emu").unwrap().into_iter().map(|r| r.framework_id).collect();
        assert_eq!(ids, vec!["ozone".to_string()]);

        uninstall(ctx, "ozone").unwrap();
        assert!(!ops::exists(&s, &sp("atmosphere/contents/01006A800016E000/exefs/subsdk9").unwrap()).unwrap());
        assert!(db.list_frameworks("emu").unwrap().is_empty());
    }

    #[test]
    fn manual_installs_are_detected_not_claimed() {
        let tmp = tempfile::tempdir().unwrap();
        let s = MemoryStorage::new();
        let db = Database::open_in_memory().unwrap();
        let layout = ModLayout::standard();
        let ctx = InstallContext { storage: &s, db: &db, emulator_id: "emu", layout: &layout };
        let mut set = ManifestSet::bundled().unwrap();
        let nro = "atmosphere/contents/01006A800016E000/romfs/skyline/plugins/libarcropolis.nro";
        ops::write_bytes(&s, &sp(nro).unwrap(), b"manual arc").unwrap();
        ops::write_bytes(&s, &sp("ultimate/arcropolis/config/1/2/version").unwrap(), b"\"4.1.4\"").unwrap();
        let st = status(ctx, &set).unwrap();
        let arc = st.iter().find(|s| s.framework_id == "arcropolis").unwrap();
        assert_eq!(arc.state, InstalledState::Unmanaged);
        assert_eq!(arc.installed_version.as_deref(), Some("4.1.4"));
        assert!(db.all_owned_files("emu").unwrap().is_empty());

        // Replacing it needs confirmation and keeps the manual copy.
        let rel = tmp.path().join("release.zip");
        zip_with(&rel, &[("atmosphere/contents/01006a800016e000/romfs/skyline/plugins/libarcropolis.nro", b"managed arc")]);
        pin(&mut set, "arcropolis", "test", &rel);
        let plan = plan_install(ctx, &set, "arcropolis", "test", &rel, &tmp.path().join("st")).unwrap();
        assert!(plan.requires_confirmation);
        assert!(execute_install(ctx, &plan, false).is_err());
        execute_install(ctx, &plan, true).unwrap();
        let kept = ops::walk_files(&s, &sp(REPLACED_DIR).unwrap()).unwrap();
        assert_eq!(ops::read_to_string(&s, &kept[0].0, 100).unwrap(), "manual arc");
    }
}
