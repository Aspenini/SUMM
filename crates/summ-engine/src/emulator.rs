//! Emulator discovery, selection and the setup state.

use std::path::Path;
use std::sync::Arc;

use summ_core::model::{EmulatorBackendInfo, EmulatorInstall, GameVersionDetection, SetupState, StorageLocation};
use summ_core::{GameVersion, Result, StoragePath, SummError};
use summ_installer::{library, recover};
use summ_platform::HostEnv;
use summ_storage::{LocalStorage, PrefixedStorage, SharedStorage, Storage, StorageStatus};

use crate::{Active, AndroidTarget, Engine};

const ACTIVE_KEY: &str = "active_emulator";
const SETUP_DONE_KEY: &str = "setup_completed";

fn game_version_key(id: &str) -> String {
    format!("game_version:{id}")
}

impl Engine {
    pub fn emulator_backends(&self) -> Vec<EmulatorBackendInfo> {
        self.registry.read().all().iter().map(|b| b.info(self.os)).collect()
    }

    /// Finds emulator installations on this computer (desktop only).
    pub fn discover_emulators(&self) -> Vec<EmulatorInstall> {
        let env = HostEnv::capture();
        self.registry.read().discover_all(&env)
    }

    /// Builds an installation from a folder or executable the user picked.
    pub fn emulator_from_path(&self, backend_id: &str, path: &str) -> Result<EmulatorInstall> {
        let backend = self.registry.read().get(backend_id)?;
        backend.from_manual_path(Path::new(path), &HostEnv::capture())
    }

    /// Android apps the user can grant access to.
    pub fn android_targets(&self) -> Vec<(String, AndroidTarget)> {
        let reg = self.registry.read();
        reg.all().iter().flat_map(|b| b.android_targets().into_iter().map(|t| (b.id().to_string(), t))).collect()
    }

    /// Builds an installation from a Storage Access Framework tree grant.
    pub fn emulator_from_android_tree(&self, backend_id: &str, package: &str, tree_uri: &str, version_name: Option<String>) -> Result<EmulatorInstall> {
        let backend = self.registry.read().get(backend_id)?;
        backend.from_android_tree(package, tree_uri, version_name.as_deref())
    }

    fn open_storage(&self, install: &EmulatorInstall) -> Result<(SharedStorage, Option<SharedStorage>)> {
        match &install.sdmc {
            StorageLocation::LocalPath { path } => {
                let p = Path::new(path);
                if !p.is_dir() {
                    std::fs::create_dir_all(p).map_err(|e| SummError::StorageUnavailable(format!("{path}: {e}")))?;
                }
                Ok((Arc::new(LocalStorage::new(p)), None))
            }
            StorageLocation::AndroidTree { tree_uri, sdmc_subpath } => {
                let factory = self.storage_factory.as_ref().ok_or_else(|| SummError::Unsupported("Android storage is not available here".into()))?;
                let root = factory.open_tree(tree_uri)?;
                let sub = if sdmc_subpath.is_empty() { probe_sdmc(root.as_ref())? } else { StoragePath::parse(sdmc_subpath)? };
                let sdmc: SharedStorage = if sub.is_root() { root.clone() } else { Arc::new(PrefixedStorage::new(root.clone(), sub)) };
                Ok((sdmc, Some(root)))
            }
            StorageLocation::Unset => Err(SummError::InvalidInput("the emulator's SD card location is unknown".into())),
        }
    }

    /// Makes an installation the active one: opens and checks its storage, rolls back any
    /// interrupted operation, and remembers the choice.
    pub fn set_active_emulator(&self, install: EmulatorInstall) -> Result<SetupState> {
        let backend = self.registry.read().get(&install.backend_id)?;
        let (sdmc, data_root) = self.open_storage(&install)?;
        let status = sdmc.check()?;
        if !status.writable {
            return Err(SummError::StorageUnavailable(status.message));
        }
        let active = Active { layout: backend.layout(), install: install.clone(), backend, sdmc, data_root };
        {
            let _g = self.op_lock.lock();
            *self.active.write() = Some(active);
            *self.active_error.write() = None;
            self.with_ctx(|ctx| {
                for msg in recover(ctx)? {
                    tracing::warn!("{msg}");
                }
                Ok(())
            })?;
        }
        self.db.upsert_emulator(&install.id, &serde_json::to_string(&install)?)?;
        self.db.set_value(ACTIVE_KEY, &install.id)?;
        let _ = self.with_ctx(library::apply_pending_arc);
        self.emit(summ_core::model::EngineEvent::LibraryChanged);
        self.emit(summ_core::model::EngineEvent::FrameworksChanged);
        Ok(self.setup_state())
    }

    pub(crate) fn restore_active(&self) {
        let Ok(Some(id)) = self.db.get_value(ACTIVE_KEY) else { return };
        let Ok(list) = self.db.list_emulators() else { return };
        let Some((_, json)) = list.into_iter().find(|(i, _)| *i == id) else { return };
        let Ok(install) = serde_json::from_str::<EmulatorInstall>(&json) else { return };
        if let Err(e) = self.set_active_emulator(install) {
            tracing::warn!("saved emulator is not available: {e}");
            *self.active_error.write() = Some(format!("The saved emulator storage is not available: {e}"));
        }
    }

    pub fn active_emulator(&self) -> Option<EmulatorInstall> {
        self.active.read().as_ref().map(|a| a.install.clone())
    }

    pub fn saved_emulators(&self) -> Vec<EmulatorInstall> {
        self.db
            .list_emulators()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, j)| serde_json::from_str(&j).ok())
            .collect()
    }

    pub fn storage_status(&self) -> Result<StorageStatus> {
        self.active()?.sdmc.check()
    }

    /// Detects the installed game update; a user override takes priority.
    pub fn game_version(&self) -> Result<GameVersionDetection> {
        let a = self.active()?;
        if let Some(v) = self.db.get_value(&game_version_key(&a.install.id))? {
            return Ok(GameVersionDetection { version: Some(v), source: "user".into(), detail: "Selected in Emulator Setup.".into() });
        }
        Ok(a.backend.detect_game_version(&a.install, a.data_root.as_deref()))
    }

    pub fn set_game_version(&self, version: Option<String>) -> Result<()> {
        let a = self.active()?;
        match version {
            Some(v) => {
                let parsed: GameVersion = v.parse()?;
                self.db.set_value(&game_version_key(&a.install.id), &parsed.to_string())
            }
            None => self.db.delete_value(&game_version_key(&a.install.id)),
        }
    }

    pub(crate) fn require_game_version(&self) -> Result<GameVersion> {
        let d = self.game_version()?;
        d.version
            .ok_or_else(|| SummError::InvalidInput("the Smash Ultimate update version is unknown; select it in Emulator Setup".into()))?
            .parse()
    }

    pub fn known_game_versions(&self) -> Vec<String> {
        self.manifests().compatibility.game.known_versions.clone()
    }

    pub fn emulator_notes(&self) -> Vec<String> {
        match self.active() {
            Ok(a) => {
                let mut n = a.backend.notes(&a.install);
                if let Some(def) = self.manifests().emulator(&a.install.backend_id) {
                    n.extend(def.limitations_for(self.os));
                }
                n
            }
            Err(_) => vec![],
        }
    }

    pub fn setup_instructions(&self, backend_id: &str) -> Vec<String> {
        self.manifests().emulator(backend_id).map(|d| d.instructions_for(self.os)).unwrap_or_default()
    }

    pub fn setup_state(&self) -> SetupState {
        let completed = self.db.get_value(SETUP_DONE_KEY).ok().flatten().is_some();
        let emulator = self.active_emulator();
        let (gv, src) = match self.game_version() {
            Ok(d) => (d.version, Some(d.source)),
            Err(_) => (None, None),
        };
        let (ok, msg) = match self.storage_status() {
            Ok(s) => (s.writable, Some(s.message)),
            Err(e) => (false, Some(e.to_string())),
        };
        SetupState { completed, emulator, game_version: gv, game_version_source: src, storage_ok: ok, storage_message: msg }
    }

    /// Marks the setup wizard as done (finished or skipped). Screens that need an emulator
    /// ask for one on their own.
    pub fn complete_setup(&self) -> Result<()> {
        self.db.set_value(SETUP_DONE_KEY, "1")
    }

    pub fn reset_setup(&self) -> Result<()> {
        self.db.delete_value(SETUP_DONE_KEY)
    }

    /// Starts the emulator (desktop).
    pub fn launch(&self, game_path: Option<String>) -> Result<()> {
        let a = self.active()?;
        a.backend.launch(&a.install, game_path.as_deref())
    }
}

/// Finds the SD card inside a granted tree: the tree itself, or its `sdmc` child.
fn probe_sdmc(root: &dyn Storage) -> Result<StoragePath> {
    for candidate in ["sdmc", ""] {
        let p = if candidate.is_empty() { StoragePath::root() } else { StoragePath::parse(candidate)? };
        let has = |sub: &str| p.join(sub).ok().and_then(|x| root.metadata(&x).ok().flatten()).is_some_and(|m| m.is_dir());
        if has("atmosphere") || has("ultimate") || (!candidate.is_empty() && root.metadata(&p)?.is_some_and(|m| m.is_dir())) {
            return Ok(p);
        }
    }
    Err(SummError::StorageUnavailable(
        "the selected folder does not look like the emulator's data or SD card folder (no sdmc, atmosphere or ultimate folder)".into(),
    ))
}
