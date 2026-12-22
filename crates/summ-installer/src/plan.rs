//! Install planning and execution.
//!
//! A plan lists every file an install will create, replace or remove, who currently owns
//! each destination, and the conflicts the user should know about. Nothing is written until
//! [`execute_install`] runs the plan inside a journaled [`Txn`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use summ_core::model::{
    ConflictKind, ConflictView, InstallPlanView, LayoutEntry, ModKind, ModOrigin, OwnerKind, PlanAction, PlannedFile, Severity,
};
use summ_core::{Result, StoragePath, SummError, now_unix};
use summ_database::{Database, ModRecord, OwnedFile, OwnerType, ShadowedFile};
use summ_storage::ops;

use crate::classify::{ARC_ROOT_FILES, ClassifyOptions, Classification, classify};
use crate::txn::Txn;
use crate::{InstallContext, Progress, REPLACED_DIR, SHADOW_DIR, arcropolis, sp};

/// What to install and how to record it.
#[derive(Clone, Debug)]
pub struct InstallRequest {
    pub name: String,
    /// Set when updating or reinstalling an existing library entry.
    pub existing_mod_id: Option<String>,
    pub origin: ModOrigin,
    pub version: Option<String>,
    pub gb_mod_id: Option<u64>,
    pub gb_file_id: Option<u64>,
    pub gb_file_md5: Option<String>,
    pub gb_date_updated: Option<i64>,
    /// Original archive file name.
    pub source_name: Option<String>,
    pub layout_overrides: Option<Vec<LayoutEntry>>,
    pub skip_bundled_loaders: bool,
}

impl InstallRequest {
    pub fn local(name: &str) -> Self {
        InstallRequest {
            name: name.to_string(),
            existing_mod_id: None,
            origin: ModOrigin::LocalArchive,
            version: None,
            gb_mod_id: None,
            gb_file_id: None,
            gb_file_md5: None,
            gb_date_updated: None,
            source_name: None,
            layout_overrides: None,
            skip_bundled_loaders: true,
        }
    }
}

/// The current occupant of a destination.
#[derive(Clone, Debug)]
pub enum Prior {
    Empty,
    /// The mod being updated owns it.
    Same(OwnedFile),
    OtherMod { file: OwnedFile, name: String },
    Framework(OwnedFile),
    Unmanaged,
}

#[derive(Clone, Debug)]
pub struct PlanItem {
    /// Staged source file; `None` for removals.
    pub source: Option<StoragePath>,
    pub dest: StoragePath,
    pub action: PlanAction,
    pub size: u64,
    pub prior: Prior,
}

#[derive(Clone, Debug)]
pub struct InstallPlan {
    pub id: String,
    pub mod_id: String,
    pub request: InstallRequest,
    pub kind: ModKind,
    pub items: Vec<PlanItem>,
    pub classification: Classification,
    pub arc_folders: BTreeSet<String>,
    pub view: InstallPlanView,
}

#[derive(Clone, Debug)]
pub struct InstallOutcome {
    pub mod_id: String,
    pub files_written: u64,
    pub bytes_written: u64,
    pub warnings: Vec<String>,
}

fn kind_of(c: &Classification, arc_folders: &BTreeSet<String>) -> ModKind {
    let mut targets = BTreeSet::new();
    for m in &c.mappings {
        if m.dest.is_some() {
            if let Some(g) = c.layout.iter().find(|g| g.source == m.group) {
                targets.insert(format!("{:?}", g.target));
            }
        }
    }
    match (targets.len(), targets.iter().next().map(String::as_str)) {
        (0, _) => ModKind::Unknown,
        (1, Some("ArcMod")) if arc_folders.len() > 1 => ModKind::Modpack,
        (1, Some("ArcMod")) => ModKind::ArcMod,
        (1, Some("SkylinePlugin")) => ModKind::Plugin,
        (1, Some("ExeFs")) => ModKind::ExeFsPatch,
        _ if arc_folders.len() > 1 => ModKind::Modpack,
        _ => ModKind::Mixed,
    }
}

/// ARCropolis asset path of an SD card file under `ultimate/mods/<folder>/`.
pub(crate) fn arc_asset(ctx: &InstallContext<'_>, path: &StoragePath) -> Option<(String, String)> {
    let rel = path.strip_prefix(&ctx.layout.arc_mods_dir)?;
    if rel.depth() < 2 {
        return None;
    }
    let folder = rel.components().next()?.to_string();
    let asset = rel.strip_components(1);
    if asset.depth() == 1 && ARC_ROOT_FILES.iter().any(|f| asset.as_str().eq_ignore_ascii_case(f)) {
        return None;
    }
    Some((folder, asset.to_lowercase()))
}

fn mod_names(db: &Database, emulator_id: &str) -> Result<HashMap<String, ModRecord>> {
    Ok(db.list_mods(emulator_id)?.into_iter().map(|m| (m.id.clone(), m)).collect())
}

/// Builds an install plan for staged files.
pub fn plan_install(ctx: InstallContext<'_>, files: &[(StoragePath, u64)], req: InstallRequest) -> Result<InstallPlan> {
    let s = ctx.storage;
    let mods = mod_names(ctx.db, ctx.emulator_id)?;
    let existing = match &req.existing_mod_id {
        Some(id) => Some(mods.get(id).ok_or_else(|| SummError::NotFound(format!("mod {id}")))?),
        None => None,
    };
    let mod_id = existing.map(|m| m.id.clone()).unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());

    let opts = ClassifyOptions { fallback_folder: req.name.clone(), skip_bundled_loaders: req.skip_bundled_loaders };
    let classification = classify(files, ctx.layout, &opts, req.layout_overrides.as_deref());

    let mut warnings = classification.warnings.clone();
    if let Some(m) = existing.filter(|m| !m.enabled) {
        warnings.push(format!("\"{}\" is disabled; installing this will enable it.", m.name));
    }
    let mut conflicts: Vec<ConflictView> = Vec::new();
    let mut items = Vec::new();
    let mut seen: HashMap<String, StoragePath> = HashMap::new();
    let mut arc_folders = BTreeSet::new();
    let mut unmanaged_replaced = Vec::new();
    let mut other_replaced: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut framework_skipped = Vec::new();

    for m in &classification.mappings {
        let Some(dest) = &m.dest else { continue };
        let key = dest.to_lowercase();
        if let Some(first) = seen.get(&key) {
            warnings.push(format!("{} and {} map to the same destination {dest}; only the first is installed", first, m.source));
            continue;
        }
        seen.insert(key, m.source.clone());
        if let Some((folder, _)) = arc_asset(&ctx, dest).or_else(|| {
            dest.strip_prefix(&ctx.layout.arc_mods_dir).and_then(|r| r.components().next().map(|f| (f.to_string(), String::new())))
        }) {
            arc_folders.insert(folder);
        }

        let owner = ctx.db.owner_of(ctx.emulator_id, dest.as_str())?;
        let on_disk = s.metadata(dest)?;
        if let Some(meta) = &on_disk {
            if meta.is_dir() {
                return Err(SummError::Conflict(format!("{dest} is a directory on the SD card; the archive expects a file there")));
            }
        }
        let (action, prior) = match owner {
            Some(f) if f.owner_type == OwnerType::Framework => {
                framework_skipped.push(dest.to_string());
                (PlanAction::Skip, Prior::Framework(f))
            }
            // The mod is disabled (its copy sits in the stash), so the file on disk is not its own.
            Some(f) if f.owner_id == mod_id && f.stashed && on_disk.is_some() => {
                unmanaged_replaced.push(dest.to_string());
                (PlanAction::Replace, Prior::Unmanaged)
            }
            Some(f) if f.owner_id == mod_id => {
                if on_disk.is_some() { (PlanAction::Replace, Prior::Same(f)) } else { (PlanAction::Create, Prior::Same(f)) }
            }
            Some(f) => {
                let name = mods.get(&f.owner_id).map(|m| m.name.clone()).unwrap_or_else(|| f.owner_id.clone());
                if f.stashed || on_disk.is_none() {
                    // The owner is disabled (its copy sits in the stash) or the file is gone.
                    (PlanAction::Create, Prior::OtherMod { file: f, name })
                } else {
                    other_replaced.entry(name.clone()).or_default().push(dest.to_string());
                    (PlanAction::Replace, Prior::OtherMod { file: f, name })
                }
            }
            None if on_disk.is_some() => {
                unmanaged_replaced.push(dest.to_string());
                (PlanAction::Replace, Prior::Unmanaged)
            }
            None => (PlanAction::Create, Prior::Empty),
        };
        items.push(PlanItem { source: Some(m.source.clone()), dest: dest.clone(), action, size: m.size, prior });
    }

    // Files of the previous version that the new version no longer contains.
    if req.existing_mod_id.is_some() {
        for f in ctx.db.files_of(OwnerType::Mod, &mod_id)? {
            if !seen.contains_key(&f.path.to_lowercase()) {
                let dest = sp(&f.path)?;
                let size = f.size;
                items.push(PlanItem { source: None, dest, action: PlanAction::Remove, size, prior: Prior::Same(f) });
            }
        }
    }

    // Disabled owners: two mods would claim the same path.
    for it in &items {
        if let Prior::OtherMod { file, name } = &it.prior {
            if file.stashed {
                conflicts.push(ConflictView {
                    kind: ConflictKind::SameFile,
                    severity: Severity::Warning,
                    subject: it.dest.to_string(),
                    mods: vec![name.clone()],
                    explanation: format!("\"{name}\" (disabled) also provides this file; it can no longer be enabled while this mod is installed."),
                });
            }
        }
    }
    for (name, paths) in &other_replaced {
        conflicts.push(ConflictView {
            kind: ConflictKind::SameFile,
            severity: Severity::Warning,
            subject: format!("{} file(s), e.g. {}", paths.len(), paths[0]),
            mods: vec![name.clone()],
            explanation: format!("These files belong to \"{name}\". They will be set aside and restored if you uninstall this mod."),
        });
    }
    if !unmanaged_replaced.is_empty() {
        conflicts.push(ConflictView {
            kind: ConflictKind::Unmanaged,
            severity: Severity::Warning,
            subject: format!("{} file(s), e.g. {}", unmanaged_replaced.len(), unmanaged_replaced[0]),
            mods: vec![],
            explanation: format!(
                "These files were not installed by SUMM. They will be moved to {REPLACED_DIR}/ on the SD card instead of being deleted."
            ),
        });
    }
    if !framework_skipped.is_empty() {
        conflicts.push(ConflictView {
            kind: ConflictKind::Framework,
            severity: Severity::Warning,
            subject: framework_skipped.join(", "),
            mods: vec![],
            explanation: "These paths belong to a framework managed by SUMM and are skipped. Manage frameworks from the Frameworks page.".into(),
        });
    }

    // ARCropolis asset overlaps with other enabled mods, and folders already in use.
    let mut asset_owners: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut folder_owners: HashMap<String, BTreeSet<String>> = HashMap::new();
    for f in ctx.db.all_owned_files(ctx.emulator_id)? {
        if f.owner_type != OwnerType::Mod || f.owner_id == mod_id {
            continue;
        }
        let Ok(path) = sp(&f.path) else { continue };
        if let Some((folder, asset)) = arc_asset(&ctx, &path) {
            folder_owners.entry(folder.to_lowercase()).or_default().insert(f.owner_id.clone());
            if !f.stashed {
                asset_owners.entry(asset).or_default().insert(f.owner_id.clone());
            }
        }
    }
    let mut overlaps: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for it in &items {
        if it.action == PlanAction::Remove || it.action == PlanAction::Skip {
            continue;
        }
        if let Some((folder, asset)) = arc_asset(&ctx, &it.dest) {
            if let Some(owners) = asset_owners.get(&asset) {
                for o in owners {
                    let other_folder_same = folder_owners.get(&folder.to_lowercase()).is_some_and(|f| f.contains(o));
                    if !other_folder_same {
                        overlaps.entry(o.clone()).or_default().push(asset.clone());
                    }
                }
            }
        }
    }
    for (owner, assets) in overlaps {
        let name = mods.get(&owner).map(|m| m.name.clone()).unwrap_or(owner);
        conflicts.push(ConflictView {
            kind: ConflictKind::ArcAsset,
            severity: Severity::Warning,
            subject: format!("{} game file(s), e.g. {}", assets.len(), assets[0]),
            mods: vec![name.clone()],
            explanation: format!("\"{name}\" replaces the same game files. ARCropolis loads only one version of each file; disable one of the mods if they misbehave together."),
        });
    }
    let mut folder_shared = false;
    for folder in &arc_folders {
        let dir = ctx.layout.arc_mods_dir.join(folder)?;
        if let Some(owners) = folder_owners.get(&folder.to_lowercase()) {
            let names: Vec<String> = owners.iter().map(|o| mods.get(o).map(|m| m.name.clone()).unwrap_or(o.clone())).collect();
            folder_shared = true;
            conflicts.push(ConflictView {
                kind: ConflictKind::SameFile,
                severity: Severity::Warning,
                subject: dir.to_string(),
                mods: names.clone(),
                explanation: format!(
                    "The folder is already used by {}. Mixing two mods in one ARCropolis folder means they can only be enabled together; consider choosing another folder name in the layout editor.",
                    names.join(", ")
                ),
            });
        } else if req.existing_mod_id.is_none() && ops::is_dir(s, &dir)? {
            folder_shared = true;
            conflicts.push(ConflictView {
                kind: ConflictKind::Unmanaged,
                severity: Severity::Warning,
                subject: dir.to_string(),
                mods: vec![],
                explanation: "A folder with this name already exists and was not installed by SUMM. Its other files are left untouched.".into(),
            });
        }
    }

    let total_bytes: u64 = items.iter().filter(|i| matches!(i.action, PlanAction::Create | PlanAction::Replace)).map(|i| i.size).sum();
    if let Some(free) = s.free_space() {
        if free < total_bytes + 16 * 1024 * 1024 {
            warnings.push(format!("Not enough free space: {total_bytes} bytes needed, {free} bytes available."));
        }
    }

    let kind = kind_of(&classification, &arc_folders);
    let files_view: Vec<PlannedFile> = items
        .iter()
        .map(|it| {
            let (owner, owner_name, reason) = match &it.prior {
                Prior::Empty => (OwnerKind::Nobody, None, None),
                Prior::Same(_) => (OwnerKind::Mod, Some(req.name.clone()), None),
                Prior::OtherMod { name, .. } => (OwnerKind::Mod, Some(name.clone()), Some("belongs to another mod".to_string())),
                Prior::Framework(f) => (OwnerKind::Framework, Some(f.owner_id.clone()), Some("framework file".to_string())),
                Prior::Unmanaged => (OwnerKind::Unmanaged, None, Some("not installed by SUMM".to_string())),
            };
            PlannedFile { dest: it.dest.to_string(), action: it.action, size: it.size, current_owner: owner, current_owner_name: owner_name, reason }
        })
        .collect();
    let count = |a: PlanAction| items.iter().filter(|i| i.action == a).count() as u64;
    let requires_confirmation = !unmanaged_replaced.is_empty() || !other_replaced.is_empty() || folder_shared;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let view = InstallPlanView {
        plan_id: id.clone(),
        title: req.name.clone(),
        files: files_view,
        layout: classification.layout.clone(),
        warnings,
        conflicts,
        requires_confirmation,
        needs_layout_review: classification.needs_review,
        total_bytes,
        create_count: count(PlanAction::Create),
        replace_count: count(PlanAction::Replace),
        remove_count: count(PlanAction::Remove),
    };
    Ok(InstallPlan { id, mod_id, request: req, kind, items, classification, arc_folders, view })
}

/// Opens a staged source file for reading.
pub trait SourceTree {
    fn open(&self, path: &StoragePath) -> Result<Box<dyn std::io::Read + Send>>;
}

impl SourceTree for summ_archives::StagedTree {
    fn open(&self, path: &StoragePath) -> Result<Box<dyn std::io::Read + Send>> {
        Ok(Box::new(summ_archives::StagedTree::open(self, path)?))
    }
}

/// Executes a plan. `confirmed` must be true when the plan requires confirmation.
pub fn execute_install(
    ctx: InstallContext<'_>,
    plan: &InstallPlan,
    source: &dyn SourceTree,
    confirmed: bool,
    mut progress: Option<Progress<'_>>,
) -> Result<InstallOutcome> {
    if plan.view.requires_confirmation && !confirmed {
        return Err(SummError::Conflict("this install replaces files that are not part of the mod; confirmation is required".into()));
    }
    if !plan.items.iter().any(|i| matches!(i.action, PlanAction::Create | PlanAction::Replace)) {
        return Err(SummError::InvalidInput("nothing to install: no files are mapped to the SD card".into()));
    }
    let total = plan.view.total_bytes;
    if let Some(free) = ctx.storage.free_space() {
        if free < total {
            return Err(SummError::Storage(format!("not enough free space ({total} bytes needed, {free} available)")));
        }
    }
    let label = format!("Install {}", plan.request.name);
    let mut txn = Txn::begin(ctx, &label)?;
    let replaced_root = sp(REPLACED_DIR)?.join(&txn.id)?;

    let mut written: Vec<OwnedFile> = Vec::new();
    let mut removed: Vec<String> = Vec::new();
    let mut shadows: Vec<ShadowedFile> = Vec::new();
    let mut warnings = Vec::new();
    let mut done = 0u64;

    // Updating a disabled mod replaces its stashed copy; the new version goes live.
    if plan.request.existing_mod_id.is_some() {
        for f in ctx.db.files_of(OwnerType::Mod, &plan.mod_id)?.iter().filter(|f| f.stashed) {
            let stash = ctx.stash_path(&plan.mod_id, &sp(&f.path)?)?;
            if ctx.storage.metadata(&stash)?.is_some() {
                txn.backup(&stash)?;
            }
        }
    }

    for it in &plan.items {
        match (&it.action, &it.prior) {
            (PlanAction::Skip, _) => continue,
            (PlanAction::Remove, prior) => {
                // A stashed file was handled above; whatever is at `dest` is not ours.
                let stashed = matches!(prior, Prior::Same(f) if f.stashed);
                if !stashed && ctx.storage.metadata(&it.dest)?.is_some() {
                    txn.backup(&it.dest)?;
                }
                removed.push(it.dest.to_string());
                continue;
            }
            (PlanAction::Replace, Prior::Same(_)) => txn.backup(&it.dest)?,
            (PlanAction::Replace, Prior::Unmanaged) => txn.move_to(&it.dest, &replaced_root.join_path(&it.dest))?,
            (PlanAction::Replace, Prior::OtherMod { file, .. }) => {
                let stash = sp(SHADOW_DIR)?.join(&file.owner_id)?.join_path(&it.dest);
                if ctx.storage.metadata(&stash)?.is_some() {
                    txn.backup(&stash)?;
                }
                txn.move_to(&it.dest, &stash)?;
                shadows.push(ShadowedFile {
                    emulator_id: ctx.emulator_id.to_string(),
                    path: it.dest.to_string(),
                    owner_id: file.owner_id.clone(),
                    by_owner_id: plan.mod_id.clone(),
                    stash_path: stash.to_string(),
                    size: file.size,
                    sha256: file.sha256.clone(),
                });
            }
            (PlanAction::Create, Prior::OtherMod { file, .. }) if !file.stashed => {
                // The other mod's file is missing from disk; it loses ownership.
                warnings.push(format!("{} was recorded for another mod but is missing; it now belongs to this mod", it.dest));
            }
            _ => {}
        }
        // A disabled owner's stashed copy stays in its stash; this mod takes the live path.
        if let Prior::OtherMod { file, .. } = &it.prior {
            if file.stashed {
                let stash = ctx.stash_path(&file.owner_id, &it.dest)?;
                let shadow = sp(SHADOW_DIR)?.join(&file.owner_id)?.join_path(&it.dest);
                if ctx.storage.metadata(&stash)?.is_some() && ctx.storage.metadata(&shadow)?.is_none() {
                    txn.move_to(&stash, &shadow)?;
                }
                shadows.push(ShadowedFile {
                    emulator_id: ctx.emulator_id.to_string(),
                    path: it.dest.to_string(),
                    owner_id: file.owner_id.clone(),
                    by_owner_id: plan.mod_id.clone(),
                    stash_path: shadow.to_string(),
                    size: file.size,
                    sha256: file.sha256.clone(),
                });
            }
        }
        let src = it.source.as_ref().ok_or_else(|| SummError::Other("plan item without a source".into()))?;
        let mut reader = source.open(src)?;
        let base = done;
        let mut cancelled = false;
        let (size, sha) = {
            let mut cb = |n: u64| -> bool {
                if let Some(p) = progress.as_mut() {
                    if !p(base + n, total) {
                        cancelled = true;
                        return false;
                    }
                }
                true
            };
            txn.write_new(&it.dest, &mut reader, Some(&mut cb))?
        };
        if cancelled {
            return Err(SummError::Cancelled);
        }
        if size != it.size {
            return Err(SummError::Integrity(format!("{} was {size} bytes, expected {}", it.dest, it.size)));
        }
        done += size;
        written.push(OwnedFile {
            emulator_id: ctx.emulator_id.to_string(),
            path: it.dest.to_string(),
            owner_type: OwnerType::Mod,
            owner_id: plan.mod_id.clone(),
            size,
            sha256: sha,
            stashed: false,
        });
    }

    let now = now_unix();
    let existing = match &plan.request.existing_mod_id {
        Some(id) => ctx.db.get_mod(id)?,
        None => None,
    };
    let r = &plan.request;
    let record = ModRecord {
        id: plan.mod_id.clone(),
        emulator_id: ctx.emulator_id.to_string(),
        name: r.name.clone(),
        kind: plan.kind,
        origin: r.origin,
        version: r.version.clone(),
        enabled: true,
        installed_at: existing.as_ref().map(|e| e.installed_at).unwrap_or(now),
        updated_at: now,
        gb_mod_id: r.gb_mod_id,
        gb_file_id: r.gb_file_id,
        gb_file_md5: r.gb_file_md5.clone(),
        gb_date_updated: r.gb_date_updated,
        latest_version: None,
        update_available: false,
        notes: existing.as_ref().and_then(|e| e.notes.clone()),
        priority: existing.as_ref().map(|e| e.priority).unwrap_or(0),
        source_name: r.source_name.clone(),
    };
    let files_written = written.len() as u64;
    let emulator_id = ctx.emulator_id.to_string();
    txn.commit(|tx| {
        Database::upsert_mod_tx(tx, &record)?;
        for p in &removed {
            Database::delete_owned_file_tx(tx, &emulator_id, p)?;
        }
        for f in &written {
            Database::put_owned_file_tx(tx, f)?;
        }
        for sh in &shadows {
            Database::put_shadow_tx(tx, sh)?;
        }
        Ok(())
    })?;

    let folders: Vec<String> = plan.arc_folders.iter().cloned().collect();
    if !folders.is_empty() {
        let report = arcropolis::sync_folders(ctx.storage, &ctx.layout.arc_config_dir, &folders, &[]);
        if report.pending {
            crate::library::remember_pending_arc(ctx, &folders)?;
        }
        warnings.extend(report.warnings);
    }
    Ok(InstallOutcome { mod_id: plan.mod_id.clone(), files_written, bytes_written: done, warnings })
}
