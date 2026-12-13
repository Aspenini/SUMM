//! Profiles: named sets of enabled mods plus framework expectations. Applying a profile
//! enables/disables mods through the library (so files move transactionally) and, when
//! configured, writes and activates an ARCropolis workspace with the same mods.
//!
//! Exported profiles reference mods by their GameBanana submission and file, never by
//! including mod files.

use std::collections::{BTreeSet, HashSet};

use serde::{Deserialize, Serialize};
use summ_core::model::{ProfileApplyReport, ProfileFramework, ProfileImportResult, ProfileMissingMod, ProfileView};
use summ_core::{Result, SummError, now_unix};
use summ_database::{OwnerType, ProfileRecord};
use summ_installer::{InstallContext, arcropolis, library};

fn active_key(emulator_id: &str) -> String {
    format!("active_profile:{emulator_id}")
}

fn to_view(p: &ProfileRecord, active: Option<&str>) -> ProfileView {
    ProfileView {
        id: p.id.clone(),
        name: p.name.clone(),
        description: p.description.clone(),
        mod_ids: p.mod_ids.clone(),
        frameworks: serde_json::from_str(&p.frameworks_json).unwrap_or_default(),
        plugin_config: p.plugin_config.clone(),
        arc_workspace: p.arc_workspace.clone(),
        active: active == Some(p.id.as_str()),
        created_at: p.created_at,
        updated_at: p.updated_at,
    }
}

pub fn list(ctx: InstallContext<'_>) -> Result<Vec<ProfileView>> {
    let active = ctx.db.get_value(&active_key(ctx.emulator_id))?;
    Ok(ctx.db.list_profiles(ctx.emulator_id)?.iter().map(|p| to_view(p, active.as_deref())).collect())
}

fn find(ctx: &InstallContext<'_>, id: &str) -> Result<ProfileRecord> {
    ctx.db
        .list_profiles(ctx.emulator_id)?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| SummError::NotFound(format!("profile {id}")))
}

fn validate_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.len() > 80 {
        return Err(SummError::InvalidInput("profile names must be 1–80 characters".into()));
    }
    Ok(n.to_string())
}

/// Saves the currently enabled mods and managed frameworks as a profile.
pub fn create_from_current(ctx: InstallContext<'_>, name: &str, description: Option<String>, arc_workspace: Option<String>) -> Result<ProfileView> {
    let name = validate_name(name)?;
    let mods: Vec<String> = ctx.db.list_mods(ctx.emulator_id)?.into_iter().filter(|m| m.enabled).map(|m| m.id).collect();
    let frameworks: Vec<ProfileFramework> = ctx
        .db
        .list_frameworks(ctx.emulator_id)?
        .into_iter()
        .map(|f| ProfileFramework { framework_id: f.framework_id, version_requirement: f.version })
        .collect();
    let now = now_unix();
    let rec = ProfileRecord {
        id: uuid::Uuid::new_v4().simple().to_string(),
        emulator_id: ctx.emulator_id.to_string(),
        name,
        description,
        frameworks_json: serde_json::to_string(&frameworks)?,
        plugin_config: None,
        arc_workspace: arc_workspace.filter(|w| !w.trim().is_empty()),
        created_at: now,
        updated_at: now,
        mod_ids: mods,
    };
    ctx.db.upsert_profile(&rec)?;
    Ok(to_view(&rec, None))
}

/// Updates a profile's name, description, workspace and mod set.
pub fn update(ctx: InstallContext<'_>, view: &ProfileView) -> Result<ProfileView> {
    let mut rec = find(&ctx, &view.id)?;
    rec.name = validate_name(&view.name)?;
    rec.description = view.description.clone();
    rec.arc_workspace = view.arc_workspace.clone().filter(|w| !w.trim().is_empty());
    let installed: HashSet<String> = ctx.db.list_mods(ctx.emulator_id)?.into_iter().map(|m| m.id).collect();
    rec.mod_ids = view.mod_ids.iter().filter(|m| installed.contains(*m)).cloned().collect();
    rec.frameworks_json = serde_json::to_string(&view.frameworks)?;
    rec.updated_at = now_unix();
    ctx.db.upsert_profile(&rec)?;
    let active = ctx.db.get_value(&active_key(ctx.emulator_id))?;
    Ok(to_view(&rec, active.as_deref()))
}

pub fn delete(ctx: InstallContext<'_>, id: &str) -> Result<()> {
    find(&ctx, id)?;
    ctx.db.delete_profile(id)?;
    if ctx.db.get_value(&active_key(ctx.emulator_id))?.as_deref() == Some(id) {
        ctx.db.delete_value(&active_key(ctx.emulator_id))?;
    }
    Ok(())
}

/// Enables exactly the profile's mods. Each mod is switched in its own transaction; a
/// failure is reported and the remaining mods are still processed.
pub fn apply(ctx: InstallContext<'_>, id: &str) -> Result<ProfileApplyReport> {
    let rec = find(&ctx, id)?;
    let wanted: HashSet<&String> = rec.mod_ids.iter().collect();
    let mut report = ProfileApplyReport { enabled: vec![], disabled: vec![], workspace_updated: None, warnings: vec![] };
    let mods = ctx.db.list_mods(ctx.emulator_id)?;
    // Disable first so files of mods leaving the profile free their paths.
    for m in mods.iter().filter(|m| m.enabled && !wanted.contains(&m.id)) {
        match library::set_enabled(ctx, &m.id, false) {
            Ok(w) => {
                report.disabled.push(m.name.clone());
                report.warnings.extend(w);
            }
            Err(e) => report.warnings.push(format!("Could not disable \"{}\": {e}", m.name)),
        }
    }
    for m in mods.iter().filter(|m| !m.enabled && wanted.contains(&m.id)) {
        match library::set_enabled(ctx, &m.id, true) {
            Ok(w) => {
                report.enabled.push(m.name.clone());
                report.warnings.extend(w);
            }
            Err(e) => report.warnings.push(format!("Could not enable \"{}\": {e}", m.name)),
        }
    }
    let missing = rec.mod_ids.iter().filter(|id| !mods.iter().any(|m| &m.id == *id)).count();
    if missing > 0 {
        report.warnings.push(format!("{missing} mod(s) of this profile are no longer installed."));
    }
    let frameworks: Vec<ProfileFramework> = serde_json::from_str(&rec.frameworks_json).unwrap_or_default();
    let installed = ctx.db.list_frameworks(ctx.emulator_id)?;
    for f in &frameworks {
        match installed.iter().find(|i| i.framework_id == f.framework_id) {
            None => report.warnings.push(format!("This profile expects {} {}, which is not installed.", f.framework_id, f.version_requirement)),
            Some(i) if i.version != f.version_requirement => report.warnings.push(format!(
                "This profile was saved with {} {}; {} is installed.",
                f.framework_id, f.version_requirement, i.version
            )),
            _ => {}
        }
    }
    if let Some(ws) = &rec.arc_workspace {
        let mut folders = BTreeSet::new();
        for id in &rec.mod_ids {
            let files = ctx.db.files_of(OwnerType::Mod, id)?;
            folders.extend(files.iter().filter_map(|f| {
                let p = summ_core::StoragePath::parse(&f.path).ok()?;
                p.strip_prefix(&ctx.layout.arc_mods_dir).filter(|r| r.depth() >= 2)?.components().next().map(str::to_string)
            }));
        }
        let folders: Vec<String> = folders.into_iter().collect();
        let configs = arcropolis::find_user_configs(ctx.storage, &ctx.layout.arc_config_dir)?;
        if configs.is_empty() {
            report.warnings.push("ARCropolis has not created its configuration yet, so the workspace could not be written.".into());
        }
        for c in configs {
            match c.set_workspace(ctx.storage, ws, &folders, true) {
                Ok(()) => report.workspace_updated = Some(ws.clone()),
                Err(e) => report.warnings.push(format!("Could not write ARCropolis workspace \"{ws}\": {e}")),
            }
        }
    }
    ctx.db.set_value(&active_key(ctx.emulator_id), id)?;
    Ok(report)
}

/// Portable profile description.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ProfileExport {
    pub format: String,
    pub schema_version: u32,
    pub name: String,
    pub description: Option<String>,
    pub arc_workspace: Option<String>,
    pub frameworks: Vec<ProfileFramework>,
    pub mods: Vec<ExportedMod>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ExportedMod {
    pub name: String,
    pub version: Option<String>,
    pub gb_mod_id: Option<u64>,
    pub gb_file_id: Option<u64>,
    pub md5: Option<String>,
}

pub const EXPORT_FORMAT: &str = "summ-profile";

pub fn export(ctx: InstallContext<'_>, id: &str) -> Result<String> {
    let rec = find(&ctx, id)?;
    let mut mods = Vec::new();
    for mid in &rec.mod_ids {
        if let Some(m) = ctx.db.get_mod(mid)? {
            mods.push(ExportedMod { name: m.name, version: m.version, gb_mod_id: m.gb_mod_id, gb_file_id: m.gb_file_id, md5: m.gb_file_md5 });
        }
    }
    let e = ProfileExport {
        format: EXPORT_FORMAT.into(),
        schema_version: 1,
        name: rec.name,
        description: rec.description,
        arc_workspace: rec.arc_workspace,
        frameworks: serde_json::from_str(&rec.frameworks_json).unwrap_or_default(),
        mods,
    };
    Ok(serde_json::to_string_pretty(&e)?)
}

/// Imports an exported profile. Installed mods are matched by GameBanana file (then
/// submission); the rest are returned as missing, with their GameBanana references.
pub fn import(ctx: InstallContext<'_>, json: &str) -> Result<ProfileImportResult> {
    if json.len() > 4 * 1024 * 1024 {
        return Err(SummError::InvalidInput("profile file is too large".into()));
    }
    let e: ProfileExport = serde_json::from_str(json).map_err(|err| SummError::InvalidInput(format!("not a SUMM profile: {err}")))?;
    if e.format != EXPORT_FORMAT || e.schema_version != 1 {
        return Err(SummError::InvalidInput("unsupported profile format or version".into()));
    }
    let installed = ctx.db.list_mods(ctx.emulator_id)?;
    let mut ids = Vec::new();
    let mut missing = Vec::new();
    for m in &e.mods {
        let hit = installed
            .iter()
            .find(|i| m.gb_file_id.is_some() && i.gb_file_id == m.gb_file_id)
            .or_else(|| installed.iter().find(|i| m.gb_mod_id.is_some() && i.gb_mod_id == m.gb_mod_id));
        match hit {
            Some(i) => ids.push(i.id.clone()),
            None => missing.push(ProfileMissingMod { name: m.name.clone(), gb_mod_id: m.gb_mod_id, gb_file_id: m.gb_file_id, md5: m.md5.clone() }),
        }
    }
    let now = now_unix();
    let rec = ProfileRecord {
        id: uuid::Uuid::new_v4().simple().to_string(),
        emulator_id: ctx.emulator_id.to_string(),
        name: validate_name(&e.name)?,
        description: e.description,
        frameworks_json: serde_json::to_string(&e.frameworks)?,
        plugin_config: None,
        arc_workspace: e.arc_workspace,
        created_at: now,
        updated_at: now,
        mod_ids: ids,
    };
    ctx.db.upsert_profile(&rec)?;
    Ok(ProfileImportResult { profile: to_view(&rec, None), missing })
}

/// Adds a mod to a profile (used after downloading a missing mod of an imported profile).
pub fn add_mod(ctx: InstallContext<'_>, profile_id: &str, mod_id: &str) -> Result<()> {
    let mut rec = find(&ctx, profile_id)?;
    if !rec.mod_ids.iter().any(|m| m == mod_id) {
        rec.mod_ids.push(mod_id.to_string());
        rec.updated_at = now_unix();
        ctx.db.upsert_profile(&rec)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use summ_core::StoragePath;
    use summ_database::{Database, ModRecord, OwnedFile};
    use summ_emulators::ModLayout;
    use summ_storage::{MemoryStorage, ops};

    fn add(ctx: &InstallContext<'_>, id: &str, gb: u64) {
        let path = format!("ultimate/mods/{id}/fighter/a.bin");
        ops::write_bytes(ctx.storage, &StoragePath::parse(&path).unwrap(), b"x").unwrap();
        let m = ModRecord {
            id: id.into(),
            emulator_id: "e".into(),
            name: id.into(),
            kind: summ_core::model::ModKind::ArcMod,
            origin: summ_core::model::ModOrigin::GameBanana,
            version: None,
            enabled: true,
            installed_at: 0,
            updated_at: 0,
            gb_mod_id: Some(gb),
            gb_file_id: Some(gb * 10),
            gb_file_md5: None,
            gb_date_updated: None,
            latest_version: None,
            update_available: false,
            notes: None,
            priority: 0,
            source_name: None,
        };
        ctx.db
            .with_tx(|tx| {
                Database::upsert_mod_tx(tx, &m)?;
                Database::put_owned_file_tx(
                    tx,
                    &OwnedFile { emulator_id: "e".into(), path, owner_type: OwnerType::Mod, owner_id: id.into(), size: 1, sha256: String::new(), stashed: false },
                )
            })
            .unwrap();
    }

    #[test]
    fn apply_export_import() {
        let s = MemoryStorage::new();
        let db = Database::open_in_memory().unwrap();
        let layout = ModLayout::standard();
        let ctx = InstallContext { storage: &s, db: &db, emulator_id: "e", layout: &layout };
        add(&ctx, "A", 1);
        add(&ctx, "B", 2);
        library::set_enabled(ctx, "B", false).unwrap();
        let p = create_from_current(ctx, "Only A", None, None).unwrap();
        assert_eq!(p.mod_ids, vec!["A".to_string()]);

        library::set_enabled(ctx, "B", true).unwrap();
        let r = apply(ctx, &p.id).unwrap();
        assert_eq!(r.disabled, vec!["B".to_string()]);
        assert!(!db.get_mod("B").unwrap().unwrap().enabled);
        assert!(list(ctx).unwrap()[0].active);

        let json = export(ctx, &p.id).unwrap();
        assert!(json.contains("\"gb_file_id\": 10"));
        let mut e: ProfileExport = serde_json::from_str(&json).unwrap();
        e.mods.push(ExportedMod { name: "Elsewhere".into(), version: None, gb_mod_id: Some(9), gb_file_id: Some(90), md5: None });
        let imported = import(ctx, &serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(imported.profile.mod_ids, vec!["A".to_string()]);
        assert_eq!(imported.missing.len(), 1);
        assert!(import(ctx, "{}").is_err());
    }
}
