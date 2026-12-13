//! ARCropolis workspace and preset integration.
//!
//! ARCropolis 4.x keeps its configuration in `sd:/ultimate/arcropolis/config/<uid0>/<uid1>/`
//! with one file per field (skyline-config `StorageHolder`):
//! * `workspace` — name of the active workspace (plain text);
//! * `workspace_list` — JSON object mapping workspace name to preset file name
//!   (`{"Default":"presets"}`);
//! * `<preset file>` — JSON array of Hash40 values, one per enabled mod folder, computed
//!   over `sd:/ultimate/mods/<folder>`.
//!
//! Since v4.1.2, ARCropolis no longer enables newly discovered mods, so a mod installed
//! into `ultimate/mods` stays disabled until it is added to the active preset.

use std::collections::{BTreeMap, BTreeSet};

use summ_core::hash40::arcropolis_mod_hash;
use summ_core::{Result, StoragePath, SummError};
use summ_storage::{Storage, ops};

pub const DEFAULT_WORKSPACE: &str = "Default";

/// One ARCropolis user configuration directory.
#[derive(Clone, Debug)]
pub struct ArcUserConfig {
    pub dir: StoragePath,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceInfo {
    pub name: String,
    pub preset_file: String,
    pub active: bool,
    pub enabled_hashes: BTreeSet<u64>,
}

fn read_text(s: &dyn Storage, p: &StoragePath) -> Result<Option<String>> {
    match s.metadata(p)? {
        Some(m) if m.is_file() => Ok(Some(ops::read_to_string(s, p, 4 * 1024 * 1024)?)),
        _ => Ok(None),
    }
}

impl ArcUserConfig {
    fn field(&self, name: &str) -> Result<StoragePath> {
        self.dir.join(name)
    }

    pub fn active_workspace(&self, s: &dyn Storage) -> Result<String> {
        Ok(read_text(s, &self.field("workspace")?)?.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| DEFAULT_WORKSPACE.into()))
    }

    pub fn workspace_list(&self, s: &dyn Storage) -> Result<BTreeMap<String, String>> {
        match read_text(s, &self.field("workspace_list")?)? {
            Some(t) => serde_json::from_str(&t).map_err(|e| SummError::Other(format!("ARCropolis workspace_list: {e}"))),
            None => Ok(BTreeMap::from([(DEFAULT_WORKSPACE.to_string(), "presets".to_string())])),
        }
    }

    fn preset_file_for(&self, s: &dyn Storage, workspace: &str) -> Result<String> {
        self.workspace_list(s)?
            .get(workspace)
            .cloned()
            .ok_or_else(|| SummError::NotFound(format!("ARCropolis workspace {workspace:?}")))
    }

    pub fn read_preset(&self, s: &dyn Storage, preset_file: &str) -> Result<BTreeSet<u64>> {
        let name = StoragePath::parse(preset_file)?;
        if name.depth() != 1 {
            return Err(SummError::InvalidInput(format!("invalid preset file name {preset_file:?}")));
        }
        match read_text(s, &self.dir.join_path(&name))? {
            Some(t) if !t.trim().is_empty() => {
                serde_json::from_str(&t).map_err(|e| SummError::Other(format!("ARCropolis preset {preset_file}: {e}")))
            }
            _ => Ok(BTreeSet::new()),
        }
    }

    fn write_preset(&self, s: &dyn Storage, preset_file: &str, set: &BTreeSet<u64>) -> Result<()> {
        let name = StoragePath::parse(preset_file)?;
        ops::write_atomic(s, &self.dir.join_path(&name), serde_json::to_string(set)?.as_bytes())
    }

    pub fn workspaces(&self, s: &dyn Storage) -> Result<Vec<WorkspaceInfo>> {
        let active = self.active_workspace(s)?;
        let mut out = Vec::new();
        for (name, file) in self.workspace_list(s)? {
            let enabled = self.read_preset(s, &file).unwrap_or_default();
            out.push(WorkspaceInfo { active: name == active, name, preset_file: file, enabled_hashes: enabled });
        }
        Ok(out)
    }

    /// Adds and removes mod folders in a workspace's preset (the active one by default).
    pub fn update_preset(&self, s: &dyn Storage, workspace: Option<&str>, enable: &[String], disable: &[String]) -> Result<()> {
        let ws = match workspace {
            Some(w) => w.to_string(),
            None => self.active_workspace(s)?,
        };
        let file = self.preset_file_for(s, &ws)?;
        let mut set = self.read_preset(s, &file)?;
        for f in disable {
            set.remove(&arcropolis_mod_hash(f));
        }
        for f in enable {
            set.insert(arcropolis_mod_hash(f));
        }
        self.write_preset(s, &file, &set)
    }

    /// Replaces a workspace's preset with exactly `folders`, creating the workspace if needed.
    pub fn set_workspace(&self, s: &dyn Storage, workspace: &str, folders: &[String], activate: bool) -> Result<()> {
        if workspace.is_empty() || workspace.contains(['/', '\\']) {
            return Err(SummError::InvalidInput("invalid workspace name".into()));
        }
        let mut list = self.workspace_list(s)?;
        let file = match list.get(workspace) {
            Some(f) => f.clone(),
            None => {
                // ARCropolis names new preset files after the workspace.
                list.insert(workspace.to_string(), workspace.to_string());
                ops::write_atomic(s, &self.field("workspace_list")?, serde_json::to_string(&list)?.as_bytes())?;
                workspace.to_string()
            }
        };
        let set: BTreeSet<u64> = folders.iter().map(|f| arcropolis_mod_hash(f)).collect();
        self.write_preset(s, &file, &set)?;
        if activate {
            ops::write_atomic(s, &self.field("workspace")?, workspace.as_bytes())?;
        }
        Ok(())
    }
}

/// Finds ARCropolis user configuration directories (`config/<uid0>/<uid1>`). Empty when
/// ARCropolis has not been started yet.
pub fn find_user_configs(s: &dyn Storage, config_root: &StoragePath) -> Result<Vec<ArcUserConfig>> {
    let mut out = Vec::new();
    if !ops::is_dir(s, config_root)? {
        return Ok(out);
    }
    for a in s.list_dir(config_root)? {
        if !a.meta.is_dir() || !a.name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let pa = config_root.join(&a.name)?;
        for b in s.list_dir(&pa)? {
            if !b.meta.is_dir() || !b.name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let dir = pa.join(&b.name)?;
            let has_config = ["version", "workspace_list", "presets", "workspace"]
                .iter()
                .any(|f| dir.join(f).ok().and_then(|p| s.metadata(&p).ok().flatten()).is_some());
            if has_config {
                out.push(ArcUserConfig { dir });
            }
        }
    }
    Ok(out)
}

/// Result of synchronizing presets after library changes.
#[derive(Clone, Debug, Default)]
pub struct SyncReport {
    pub configs_updated: usize,
    pub pending: bool,
    pub warnings: Vec<String>,
}

/// Enables/disables mod folders in the active workspace of every ARCropolis user.
pub fn sync_folders(s: &dyn Storage, config_root: &StoragePath, enable: &[String], disable: &[String]) -> SyncReport {
    let mut report = SyncReport::default();
    match find_user_configs(s, config_root) {
        Ok(configs) if configs.is_empty() => {
            report.pending = true;
            report.warnings.push(
                "ARCropolis has not created its configuration yet. Launch Smash once with ARCropolis installed; SUMM then enables your mods in the active workspace.".into(),
            );
        }
        Ok(configs) => {
            for c in configs {
                match c.update_preset(s, None, enable, disable) {
                    Ok(()) => report.configs_updated += 1,
                    Err(e) => report.warnings.push(format!("Could not update ARCropolis workspace in {}: {e}", c.dir)),
                }
            }
        }
        Err(e) => report.warnings.push(format!("Could not read ARCropolis configuration: {e}")),
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use summ_storage::MemoryStorage;

    #[test]
    fn updates_presets_like_arcropolis() {
        let s = MemoryStorage::new();
        let root = StoragePath::parse("ultimate/arcropolis/config").unwrap();
        let dir = root.join("123/456").unwrap();
        ops::write_bytes(&s, &dir.join("version").unwrap(), b"4.1.4").unwrap();
        ops::write_bytes(&s, &dir.join("workspace").unwrap(), b"Default").unwrap();
        ops::write_bytes(&s, &dir.join("workspace_list").unwrap(), br#"{"Default":"presets"}"#).unwrap();
        ops::write_bytes(&s, &dir.join("presets").unwrap(), b"[]").unwrap();

        let r = sync_folders(&s, &root, &["Cool Mario".into()], &[]);
        assert_eq!(r.configs_updated, 1);
        let text = ops::read_to_string(&s, &dir.join("presets").unwrap(), 1024).unwrap();
        let set: BTreeSet<u64> = serde_json::from_str(&text).unwrap();
        assert!(set.contains(&arcropolis_mod_hash("Cool Mario")));

        let cfg = &find_user_configs(&s, &root).unwrap()[0];
        cfg.set_workspace(&s, "Competitive", &["A".into()], true).unwrap();
        assert_eq!(cfg.active_workspace(&s).unwrap(), "Competitive");
        let ws = cfg.workspaces(&s).unwrap();
        assert_eq!(ws.len(), 2);
        assert!(ws.iter().find(|w| w.name == "Competitive").unwrap().enabled_hashes.contains(&arcropolis_mod_hash("A")));
    }

    #[test]
    fn reports_pending_when_unconfigured() {
        let s = MemoryStorage::new();
        let r = sync_folders(&s, &StoragePath::parse("ultimate/arcropolis/config").unwrap(), &["X".into()], &[]);
        assert!(r.pending);
    }
}
