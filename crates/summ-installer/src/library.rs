//! Installed mod library operations.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use summ_core::model::{
    ConflictKind, ConflictView, FileState, InstalledModView, ModFileView, ModKind, ModOrigin, RelationKind, Severity,
};
use summ_core::{Result, StoragePath, SummError, now_unix};
use summ_database::{Database, ModRecord, OwnedFile, OwnerType, ShadowedFile};
use summ_storage::ops;

use crate::classify::FRAMEWORK_PLUGINS;
use crate::plan::arc_asset;
use crate::txn::Txn;
use crate::{InstallContext, SHADOW_DIR, arcropolis, sp};

fn pending_key(ctx: &InstallContext<'_>) -> String {
    format!("arc_pending:{}", ctx.emulator_id)
}

/// Remembers ARCropolis folders to enable once ARCropolis has created its configuration.
pub fn remember_pending_arc(ctx: InstallContext<'_>, folders: &[String]) -> Result<()> {
    let key = pending_key(&ctx);
    let mut set: BTreeSet<String> = ctx.db.get_json(&key)?.unwrap_or_default();
    set.extend(folders.iter().cloned());
    ctx.db.set_json(&key, &set)
}

/// Enables remembered folders if ARCropolis' configuration now exists. Run at startup and
/// after the user launched the game.
pub fn apply_pending_arc(ctx: InstallContext<'_>) -> Result<arcropolis::SyncReport> {
    let key = pending_key(&ctx);
    let set: BTreeSet<String> = ctx.db.get_json(&key)?.unwrap_or_default();
    if set.is_empty() {
        return Ok(arcropolis::SyncReport::default());
    }
    // Only folders of mods that are still installed and enabled.
    let mut live = BTreeSet::new();
    for m in ctx.db.list_mods(ctx.emulator_id)? {
        if m.enabled {
            live.extend(arc_folders_of(&ctx, &ctx.db.files_of(OwnerType::Mod, &m.id)?));
        }
    }
    let folders: Vec<String> = set.into_iter().filter(|f| live.contains(f)).collect();
    let report = arcropolis::sync_folders(ctx.storage, &ctx.layout.arc_config_dir, &folders, &[]);
    if !report.pending {
        ctx.db.delete_value(&key)?;
    }
    Ok(report)
}

pub(crate) fn arc_folders_of(ctx: &InstallContext<'_>, files: &[OwnedFile]) -> BTreeSet<String> {
    files
        .iter()
        .filter_map(|f| sp(&f.path).ok())
        .filter_map(|p| p.strip_prefix(&ctx.layout.arc_mods_dir).filter(|r| r.depth() >= 2).and_then(|r| r.components().next().map(str::to_string)))
        .collect()
}

fn to_view(ctx: &InstallContext<'_>, m: &ModRecord, files: &[OwnedFile], shadowed: &[ShadowedFile], names: &HashMap<String, String>) -> InstalledModView {
    let mut issues = Vec::new();
    if !shadowed.is_empty() {
        let mut by: BTreeMap<String, usize> = BTreeMap::new();
        for s in shadowed {
            *by.entry(names.get(&s.by_owner_id).cloned().unwrap_or(s.by_owner_id.clone())).or_default() += 1;
        }
        for (name, n) in by {
            issues.push(format!("{n} file(s) overridden by \"{name}\""));
        }
    }
    if files.is_empty() && shadowed.is_empty() {
        issues.push("No files recorded for this mod".into());
    }
    InstalledModView {
        id: m.id.clone(),
        name: m.name.clone(),
        kind: m.kind,
        origin: m.origin,
        version: m.version.clone(),
        enabled: m.enabled,
        installed_at: m.installed_at,
        updated_at: m.updated_at,
        file_count: files.len() as u64,
        total_bytes: files.iter().map(|f| f.size).sum(),
        gb_mod_id: m.gb_mod_id,
        gb_file_id: m.gb_file_id,
        gb_profile_url: m.gb_mod_id.map(|id| format!("https://gamebanana.com/mods/{id}")),
        update_available: m.update_available,
        latest_version: m.latest_version.clone(),
        arc_folders: arc_folders_of(ctx, files).into_iter().collect(),
        issues,
        notes: m.notes.clone(),
        priority: m.priority,
    }
}

pub fn list_mods(ctx: InstallContext<'_>) -> Result<Vec<InstalledModView>> {
    let mods = ctx.db.list_mods(ctx.emulator_id)?;
    let names: HashMap<String, String> = mods.iter().map(|m| (m.id.clone(), m.name.clone())).collect();
    let mut owned: HashMap<String, Vec<OwnedFile>> = HashMap::new();
    for f in ctx.db.all_owned_files(ctx.emulator_id)? {
        if f.owner_type == OwnerType::Mod {
            owned.entry(f.owner_id.clone()).or_default().push(f);
        }
    }
    let mut out = Vec::with_capacity(mods.len());
    for m in &mods {
        let shadowed = ctx.db.shadows_of(&m.id)?;
        out.push(to_view(&ctx, m, owned.get(&m.id).map(Vec::as_slice).unwrap_or(&[]), &shadowed, &names));
    }
    Ok(out)
}

pub fn get_mod(ctx: InstallContext<'_>, id: &str) -> Result<InstalledModView> {
    let m = ctx.db.get_mod(id)?.ok_or_else(|| SummError::NotFound(format!("mod {id}")))?;
    let names: HashMap<String, String> = ctx.db.list_mods(ctx.emulator_id)?.into_iter().map(|m| (m.id, m.name)).collect();
    let files = ctx.db.files_of(OwnerType::Mod, id)?;
    Ok(to_view(&ctx, &m, &files, &ctx.db.shadows_of(id)?, &names))
}

/// Where a recorded file currently lives.
fn location(ctx: &InstallContext<'_>, f: &OwnedFile) -> Result<StoragePath> {
    let p = sp(&f.path)?;
    if f.stashed { ctx.stash_path(&f.owner_id, &p) } else { Ok(p) }
}

/// Checks a mod's files. `deep` also re-hashes contents (slow on large mods).
pub fn mod_files(ctx: InstallContext<'_>, id: &str, deep: bool) -> Result<Vec<ModFileView>> {
    let mut out = Vec::new();
    for f in ctx.db.files_of(OwnerType::Mod, id)? {
        let loc = location(&ctx, &f)?;
        let state = match ctx.storage.metadata(&loc)? {
            None => FileState::Missing,
            Some(m) if !m.is_file() || m.size != f.size => FileState::Modified,
            Some(_) if deep && ops::sha256(ctx.storage, &loc)? != f.sha256 => FileState::Modified,
            Some(_) if f.stashed => FileState::Stashed,
            Some(_) => FileState::Ok,
        };
        out.push(ModFileView { path: f.path.clone(), size: f.size, state, sha256: f.sha256.clone() });
    }
    Ok(out)
}

/// Arc folders whose every file belongs to `files` (so the folder can be moved as a whole).
fn wholly_owned_folders(ctx: &InstallContext<'_>, root_of: impl Fn(&StoragePath) -> Result<StoragePath>, files: &[OwnedFile]) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    let paths: HashSet<String> = files.iter().map(|f| f.path.to_lowercase()).collect();
    for folder in arc_folders_of(ctx, files) {
        let live_dir = ctx.layout.arc_mods_dir.join(&folder)?;
        let dir = root_of(&live_dir)?;
        if !ops::is_dir(ctx.storage, &dir)? {
            continue;
        }
        let on_disk = ops::walk_files(ctx.storage, &dir)?;
        let all_ours = on_disk.iter().all(|(p, _)| {
            let rel = p.strip_prefix(&dir).map(|r| live_dir.join_path(&r).to_lowercase());
            rel.is_some_and(|r| paths.contains(&r))
        });
        if all_ours && !on_disk.is_empty() {
            out.insert(folder);
        }
    }
    Ok(out)
}

/// Enables or disables a mod by moving its files between the SD card and SUMM's stash.
pub fn set_enabled(ctx: InstallContext<'_>, id: &str, enabled: bool) -> Result<Vec<String>> {
    let mut m = ctx.db.get_mod(id)?.ok_or_else(|| SummError::NotFound(format!("mod {id}")))?;
    if m.enabled == enabled {
        return Ok(vec![]);
    }
    let files = ctx.db.files_of(OwnerType::Mod, id)?;
    let mut warnings = Vec::new();
    let mut txn = Txn::begin(ctx, &format!("{} {}", if enabled { "Enable" } else { "Disable" }, m.name))?;
    let folders: Vec<String>;

    if !enabled {
        let live: Vec<OwnedFile> = files.iter().filter(|f| !f.stashed).cloned().collect();
        let whole = wholly_owned_folders(&ctx, |p| Ok(p.clone()), &live)?;
        for folder in &whole {
            let dir = ctx.layout.arc_mods_dir.join(folder)?;
            txn.move_to(&dir, &ctx.stash_path(id, &dir)?)?;
        }
        for f in &live {
            let p = sp(&f.path)?;
            if arc_asset(&ctx, &p).is_some_and(|(folder, _)| whole.contains(&folder))
                || p.strip_prefix(&ctx.layout.arc_mods_dir).and_then(|r| r.components().next().map(str::to_string)).is_some_and(|f| whole.contains(&f))
            {
                continue;
            }
            if ctx.storage.metadata(&p)?.is_none() {
                warnings.push(format!("{p} was already missing"));
                continue;
            }
            txn.move_to(&p, &ctx.stash_path(id, &p)?)?;
        }
        folders = arc_folders_of(&ctx, &live).into_iter().collect();
    } else {
        let stashed: Vec<OwnedFile> = files.iter().filter(|f| f.stashed).cloned().collect();
        // Refuse to enable over files that appeared in the meantime.
        let mut blocked = Vec::new();
        for f in &stashed {
            let p = sp(&f.path)?;
            if ctx.storage.metadata(&p)?.is_some() {
                blocked.push(f.path.clone());
            }
        }
        if !blocked.is_empty() {
            return Err(SummError::Conflict(format!(
                "cannot enable \"{}\": {} file(s) now exist at its paths (e.g. {}). Remove or uninstall what put them there first.",
                m.name,
                blocked.len(),
                blocked[0]
            )));
        }
        let whole = wholly_owned_folders(&ctx, |p| ctx.stash_path(id, p), &stashed)?;
        let mut moved = HashSet::new();
        for folder in &whole {
            let dir = ctx.layout.arc_mods_dir.join(folder)?;
            if ctx.storage.metadata(&dir)?.is_none() {
                txn.move_to(&ctx.stash_path(id, &dir)?, &dir)?;
                moved.insert(folder.clone());
            }
        }
        for f in &stashed {
            let p = sp(&f.path)?;
            let in_moved = p
                .strip_prefix(&ctx.layout.arc_mods_dir)
                .filter(|r| r.depth() >= 2)
                .and_then(|r| r.components().next().map(str::to_string))
                .is_some_and(|f| moved.contains(&f));
            if in_moved {
                continue;
            }
            let from = ctx.stash_path(id, &p)?;
            if ctx.storage.metadata(&from)?.is_none() {
                warnings.push(format!("{p} is missing from the stash"));
                continue;
            }
            txn.move_to(&from, &p)?;
        }
        folders = arc_folders_of(&ctx, &stashed).into_iter().collect();
    }

    m.enabled = enabled;
    m.updated_at = now_unix();
    txn.commit(|tx| {
        Database::set_owner_stashed_tx(tx, OwnerType::Mod, id, !enabled)?;
        Database::upsert_mod_tx(tx, &m)?;
        Ok(())
    })?;

    if !folders.is_empty() {
        let (en, dis) = if enabled { (folders.clone(), vec![]) } else { (vec![], folders.clone()) };
        let report = arcropolis::sync_folders(ctx.storage, &ctx.layout.arc_config_dir, &en, &dis);
        if report.pending && enabled {
            remember_pending_arc(ctx, &folders)?;
        }
        if !report.pending {
            warnings.extend(report.warnings);
        }
    }
    Ok(warnings)
}

/// Removes a mod: deletes its files, restores files of other mods it overwrote, and forgets
/// it. Files SUMM did not install are not touched.
pub fn uninstall(ctx: InstallContext<'_>, id: &str) -> Result<Vec<String>> {
    let m = ctx.db.get_mod(id)?.ok_or_else(|| SummError::NotFound(format!("mod {id}")))?;
    let files = ctx.db.files_of(OwnerType::Mod, id)?;
    let mut warnings = Vec::new();
    let mut txn = Txn::begin(ctx, &format!("Uninstall {}", m.name))?;

    let kept_root = StoragePath::parse(crate::KEPT_DIR)?.join(&format!("{}-{}", sanitize_component(&m.name), &id[..id.len().min(8)]))?;
    let mut kept = 0usize;
    for f in &files {
        let loc = location(&ctx, f)?;
        match ctx.storage.metadata(&loc)? {
            Some(meta) if meta.is_file() => {
                // A file changed since installation may hold the user's own edits: keep it.
                let changed = meta.size != f.size || ops::sha256(ctx.storage, &loc)? != f.sha256;
                if changed {
                    let dest = kept_root.join(&f.path)?;
                    if ops::exists(ctx.storage, &dest)? {
                        txn.backup(&dest)?;
                    }
                    txn.move_to(&loc, &dest)?;
                    kept += 1;
                } else {
                    txn.backup(&loc)?;
                }
            }
            Some(_) => warnings.push(format!("{loc} is not a file; left in place")),
            None => {}
        }
    }
    // Our own files that other mods had overwritten.
    for sh in ctx.db.shadows_of(id)? {
        let p = sp(&sh.stash_path)?;
        if ctx.storage.metadata(&p)?.is_some() {
            txn.backup(&p)?;
        }
    }

    // Files of other mods this mod had overwritten.
    let own_paths: HashSet<String> = files.iter().map(|f| f.path.to_lowercase()).collect();
    let mut restored: Vec<(OwnedFile, ShadowedFile)> = Vec::new();
    let mut reassigned: Vec<ShadowedFile> = Vec::new();
    let mut dropped: Vec<ShadowedFile> = Vec::new();
    for sh in ctx.db.shadows_by(id)? {
        let stash = sp(&sh.stash_path)?;
        let owner = ctx.db.get_mod(&sh.owner_id)?;
        if !own_paths.contains(&sh.path.to_lowercase()) {
            // Someone else overwrote the path after us: they now hold it.
            if let Some(cur) = ctx.db.owner_of(ctx.emulator_id, &sh.path)? {
                if cur.owner_type == OwnerType::Mod && cur.owner_id != id {
                    reassigned.push(ShadowedFile { by_owner_id: cur.owner_id, ..sh.clone() });
                    continue;
                }
            }
        }
        if ctx.storage.metadata(&stash)?.is_none() {
            warnings.push(format!("the original copy of {} is missing; it could not be restored", sh.path));
            dropped.push(sh);
            continue;
        }
        let Some(owner) = owner else {
            txn.backup(&stash)?;
            dropped.push(sh);
            continue;
        };
        let path = sp(&sh.path)?;
        let target = if owner.enabled { path.clone() } else { ctx.stash_path(&owner.id, &path)? };
        if ctx.storage.metadata(&target)?.is_some() {
            warnings.push(format!("{target} is occupied; the original copy of {} stays in {SHADOW_DIR}", sh.path));
            continue;
        }
        txn.move_to(&stash, &target)?;
        restored.push((
            OwnedFile {
                emulator_id: ctx.emulator_id.to_string(),
                path: sh.path.clone(),
                owner_type: OwnerType::Mod,
                owner_id: owner.id.clone(),
                size: sh.size,
                sha256: sh.sha256.clone(),
                stashed: !owner.enabled,
            },
            sh,
        ));
    }

    if kept > 0 {
        warnings.push(format!("{kept} file(s) had been changed since installation and were kept in {kept_root} instead of being deleted"));
    }

    let folders = arc_folders_of(&ctx, &files);
    let emulator_id = ctx.emulator_id.to_string();
    txn.commit(|tx| {
        Database::delete_mod_tx(tx, id)?;
        for (f, sh) in &restored {
            Database::put_owned_file_tx(tx, f)?;
            Database::delete_shadow_tx(tx, &emulator_id, &sh.path, &sh.owner_id)?;
        }
        for sh in &dropped {
            Database::delete_shadow_tx(tx, &emulator_id, &sh.path, &sh.owner_id)?;
        }
        for sh in &reassigned {
            Database::put_shadow_tx(tx, sh)?;
        }
        Ok(())
    })?;

    let gone: Vec<String> = folders
        .into_iter()
        .filter(|f| ctx.layout.arc_mods_dir.join(f).ok().is_some_and(|d| !ops::exists(ctx.storage, &d).unwrap_or(true)))
        .collect();
    if !gone.is_empty() {
        let report = arcropolis::sync_folders(ctx.storage, &ctx.layout.arc_config_dir, &[], &gone);
        if !report.pending {
            warnings.extend(report.warnings);
        }
    }
    Ok(warnings)
}

/// Conflicts among installed, enabled mods.
pub fn conflicts(ctx: InstallContext<'_>) -> Result<Vec<ConflictView>> {
    let mods: HashMap<String, ModRecord> = ctx.db.list_mods(ctx.emulator_id)?.into_iter().map(|m| (m.id.clone(), m)).collect();
    let mut by_asset: HashMap<String, BTreeSet<(String, String)>> = HashMap::new();
    for f in ctx.db.all_owned_files(ctx.emulator_id)? {
        if f.owner_type != OwnerType::Mod || f.stashed {
            continue;
        }
        let Ok(p) = sp(&f.path) else { continue };
        if let Some((folder, asset)) = arc_asset(&ctx, &p) {
            by_asset.entry(asset).or_default().insert((f.owner_id.clone(), folder));
        }
    }
    let mut pairs: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (asset, owners) in by_asset {
        let ids: BTreeSet<&String> = owners.iter().map(|(o, _)| o).collect();
        if ids.len() < 2 {
            continue;
        }
        let ids: Vec<&String> = ids.into_iter().collect();
        for i in 0..ids.len() {
            for j in i + 1..ids.len() {
                pairs.entry((ids[i].clone(), ids[j].clone())).or_default().push(asset.clone());
            }
        }
    }
    let name = |id: &str| mods.get(id).map(|m| m.name.clone()).unwrap_or_else(|| id.to_string());
    let mut out = Vec::new();
    for ((a, b), mut assets) in pairs {
        assets.sort();
        out.push(ConflictView {
            kind: ConflictKind::ArcAsset,
            severity: Severity::Warning,
            subject: format!("{} game file(s), e.g. {}", assets.len(), assets[0]),
            mods: vec![name(&a), name(&b)],
            explanation: "Both mods replace the same game files. ARCropolis loads only one version of each file, so one mod may appear partially broken.".into(),
        });
    }
    for m in mods.values().filter(|m| m.enabled) {
        for r in ctx.db.relations_of(&m.id)? {
            let target = r.target_mod_id.as_deref().and_then(|t| mods.get(t));
            match r.kind {
                RelationKind::ConflictsWith => {
                    if let Some(t) = target.filter(|t| t.enabled) {
                        out.push(ConflictView {
                            kind: ConflictKind::Declared,
                            severity: Severity::Warning,
                            subject: format!("{} ↔ {}", m.name, t.name),
                            mods: vec![m.name.clone(), t.name.clone()],
                            explanation: r.detail.clone().unwrap_or_else(|| "These mods are marked as incompatible.".into()),
                        });
                    }
                }
                RelationKind::Requires if r.target_framework.is_none() => {
                    let satisfied = target.is_some_and(|t| t.enabled)
                        || r.target_url.as_deref().and_then(gb_id_from_url).is_some_and(|gb| mods.values().any(|o| o.enabled && o.gb_mod_id == Some(gb)));
                    if !satisfied {
                        out.push(ConflictView {
                            kind: ConflictKind::Declared,
                            severity: Severity::Warning,
                            subject: format!("{} requires {}", m.name, r.target_name),
                            mods: vec![m.name.clone()],
                            explanation: "A requirement listed by the mod is not installed or is disabled.".into(),
                        });
                    }
                }
                RelationKind::Requires => {}
            }
        }
    }
    Ok(out)
}

/// Extracts a GameBanana mod ID from a `gamebanana.com/mods/<id>` URL.
pub fn gb_id_from_url(url: &str) -> Option<u64> {
    let u = url.split(['?', '#']).next()?;
    let rest = u.split("gamebanana.com/mods/").nth(1)?;
    rest.split('/').next()?.parse().ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnmanagedKind {
    ArcFolder,
    Plugin,
}

/// Content on the SD card that SUMM did not install.
#[derive(Clone, Debug, PartialEq)]
pub struct UnmanagedItem {
    pub path: String,
    pub kind: UnmanagedKind,
    pub file_count: u64,
    pub bytes: u64,
}

/// Lists manually installed ARCropolis folders and plugins. Framework plugins are excluded
/// (the framework manager reports them).
pub fn scan_unmanaged(ctx: InstallContext<'_>) -> Result<Vec<UnmanagedItem>> {
    let owned: HashSet<String> = ctx.db.all_owned_files(ctx.emulator_id)?.into_iter().map(|f| f.path.to_lowercase()).collect();
    let mods_dir_lc = sp(&ctx.layout.arc_mods_dir.to_lowercase())?;
    let owned_folders: HashSet<String> = owned
        .iter()
        .filter_map(|p| sp(p).ok())
        .filter_map(|p| p.strip_prefix(&mods_dir_lc).filter(|r| r.depth() >= 2).and_then(|r| r.components().next().map(str::to_string)))
        .collect();
    let mut out = Vec::new();
    if ops::is_dir(ctx.storage, &ctx.layout.arc_mods_dir)? {
        for e in ctx.storage.list_dir(&ctx.layout.arc_mods_dir)? {
            if !e.meta.is_dir() || owned_folders.contains(&e.name.to_lowercase()) {
                continue;
            }
            let dir = ctx.layout.arc_mods_dir.join(&e.name)?;
            let files = ops::walk_files(ctx.storage, &dir)?;
            if files.is_empty() {
                continue;
            }
            out.push(UnmanagedItem {
                path: dir.to_string(),
                kind: UnmanagedKind::ArcFolder,
                file_count: files.len() as u64,
                bytes: files.iter().map(|(_, m)| m.size).sum(),
            });
        }
    }
    if ops::is_dir(ctx.storage, &ctx.layout.plugins_dir)? {
        for e in ctx.storage.list_dir(&ctx.layout.plugins_dir)? {
            let lname = e.name.to_lowercase();
            if !e.meta.is_file() || !lname.ends_with(".nro") || FRAMEWORK_PLUGINS.contains(&lname.as_str()) {
                continue;
            }
            let p = ctx.layout.plugins_dir.join(&e.name)?;
            if owned.contains(&p.to_lowercase()) {
                continue;
            }
            out.push(UnmanagedItem { path: p.to_string(), kind: UnmanagedKind::Plugin, file_count: 1, bytes: e.meta.size });
        }
    }
    Ok(out)
}

/// Adds manually installed content to the library without moving it.
pub fn adopt(ctx: InstallContext<'_>, path: &str, name: Option<&str>) -> Result<String> {
    let p = sp(path)?;
    let meta = ctx.storage.metadata(&p)?.ok_or_else(|| SummError::NotFound(path.to_string()))?;
    let (files, kind) = if meta.is_dir() {
        if p.parent().as_ref() != Some(&ctx.layout.arc_mods_dir) {
            return Err(SummError::InvalidInput("only folders directly inside ultimate/mods can be adopted".into()));
        }
        (ops::walk_files(ctx.storage, &p)?, ModKind::ArcMod)
    } else {
        if !p.starts_with(&ctx.layout.plugins_dir) {
            return Err(SummError::InvalidInput("only plugin files in the Skyline plugins folder can be adopted".into()));
        }
        (vec![(p.clone(), meta)], ModKind::Plugin)
    };
    for (f, _) in &files {
        if ctx.db.owner_of(ctx.emulator_id, f.as_str())?.is_some() {
            return Err(SummError::Conflict(format!("{f} is already managed by SUMM")));
        }
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    let mut owned = Vec::with_capacity(files.len());
    for (f, m) in &files {
        owned.push(OwnedFile {
            emulator_id: ctx.emulator_id.to_string(),
            path: f.to_string(),
            owner_type: OwnerType::Mod,
            owner_id: id.clone(),
            size: m.size,
            sha256: ops::sha256(ctx.storage, f)?,
            stashed: false,
        });
    }
    let now = now_unix();
    let display = name.map(str::to_string).unwrap_or_else(|| p.file_name().unwrap_or("Mod").trim_end_matches(".nro").to_string());
    let record = ModRecord {
        id: id.clone(),
        emulator_id: ctx.emulator_id.to_string(),
        name: display,
        kind,
        origin: ModOrigin::Adopted,
        version: None,
        enabled: true,
        installed_at: now,
        updated_at: now,
        gb_mod_id: None,
        gb_file_id: None,
        gb_file_md5: None,
        gb_date_updated: None,
        latest_version: None,
        update_available: false,
        notes: None,
        priority: 0,
        source_name: None,
    };
    ctx.db.with_tx(|tx| {
        Database::upsert_mod_tx(tx, &record)?;
        for f in &owned {
            Database::put_owned_file_tx(tx, f)?;
        }
        Ok(())
    })?;
    Ok(id)
}

/// A file-name-safe version of a display name.
fn sanitize_component(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')') { c } else { '_' })
        .collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "mod".into() } else { s.chars().take(60).collect() }
}
