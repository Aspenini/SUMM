//! Emulator backends.
//!
//! The core application talks to emulators only through [`EmulatorBackend`]. Each
//! emulator gets its own adapter; adapters are registered in an [`EmulatorRegistry`] and
//! read their data (paths, Android packages, instructions) from `emulators.json`, so a new
//! emulator is supported by adding an adapter without changing the core. Backends never
//! assume another emulator's layout.

pub mod eden;
mod ini;

use std::path::Path;
use std::sync::Arc;

use summ_compatibility::ManifestSet;
use summ_core::model::{EmulatorBackendInfo, EmulatorInstall, GameVersionDetection};
use summ_core::{OsKind, Result, StoragePath, SummError};
use summ_platform::HostEnv;
use summ_storage::Storage;

/// SDMC-relative locations a backend uses for Smash mods.
#[derive(Clone, Debug)]
pub struct ModLayout {
    /// `atmosphere/contents/<title id>` (LayeredFS for Smash).
    pub contents_dir: StoragePath,
    pub exefs_dir: StoragePath,
    pub romfs_dir: StoragePath,
    pub plugins_dir: StoragePath,
    pub arc_mods_dir: StoragePath,
    pub arc_config_dir: StoragePath,
}

impl ModLayout {
    /// The standard Atmosphère-style SD card layout, which Eden reads from
    /// `sdmc/atmosphere/contents/<TITLE ID>` (src/core/hle/service/filesystem/filesystem.cpp).
    pub fn standard() -> Self {
        let p = |s: &str| StoragePath::parse(s).expect("static path");
        ModLayout {
            contents_dir: p(summ_core::SMASH_CONTENTS_DIR),
            exefs_dir: p(summ_core::EXEFS_DIR),
            romfs_dir: p("atmosphere/contents/01006A800016E000/romfs"),
            plugins_dir: p(summ_core::PLUGINS_DIR),
            arc_mods_dir: p(summ_core::ARC_MODS_DIR),
            arc_config_dir: p(summ_core::ARC_CONFIG_DIR),
        }
    }
}

/// An Android app an emulator backend can be reached through.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AndroidTarget {
    pub package: String,
    pub variant: String,
    /// Authority of the emulator's `DocumentsProvider`.
    pub documents_authority: String,
    /// Document ID of the provider's root (used to build the initial picker URI).
    pub root_document_id: String,
    /// SD card directory relative to the granted tree.
    pub sdmc_subpath: String,
}

pub trait EmulatorBackend: Send + Sync {
    fn id(&self) -> &str;
    fn info(&self, os: OsKind) -> EmulatorBackendInfo;
    /// Finds installations on desktop systems.
    fn discover(&self, env: &HostEnv) -> Vec<EmulatorInstall>;
    /// Builds an installation from a directory the user selected (the data directory, a
    /// portable `user` directory, the executable's directory or the SD card itself).
    fn from_manual_path(&self, path: &Path, env: &HostEnv) -> Result<EmulatorInstall>;
    /// Android apps this backend supports.
    fn android_targets(&self) -> Vec<AndroidTarget>;
    /// Builds an installation from an Android Storage Access Framework tree grant.
    fn from_android_tree(&self, package: &str, tree_uri: &str, version_name: Option<&str>) -> Result<EmulatorInstall>;
    /// Re-reads the emulator version for an installation.
    fn detect_version(&self, install: &EmulatorInstall) -> Option<String>;
    /// Determines the installed Smash Ultimate update from emulator metadata.
    /// `data_root` is the emulator's data directory when it is reachable through storage
    /// (Android trees); desktop backends read native paths.
    fn detect_game_version(&self, install: &EmulatorInstall, data_root: Option<&dyn Storage>) -> GameVersionDetection;
    fn layout(&self) -> ModLayout {
        ModLayout::standard()
    }
    /// Starts the emulator (desktop). `game_path` launches a specific game file.
    fn launch(&self, install: &EmulatorInstall, game_path: Option<&str>) -> Result<()>;
    /// Emulator-specific caveats for diagnostics and the setup wizard.
    fn notes(&self, install: &EmulatorInstall) -> Vec<String>;
}

/// Registry of available backends.
#[derive(Clone, Default)]
pub struct EmulatorRegistry {
    backends: Vec<Arc<dyn EmulatorBackend>>,
}

impl EmulatorRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry with every built-in backend whose data is present in the manifests.
    pub fn with_builtin(manifests: &ManifestSet) -> Self {
        let mut r = Self::new();
        if let Some(def) = manifests.emulator("eden") {
            r.register(Arc::new(eden::EdenBackend::new(def.clone())));
        }
        r
    }

    pub fn register(&mut self, backend: Arc<dyn EmulatorBackend>) {
        self.backends.retain(|b| b.id() != backend.id());
        self.backends.push(backend);
    }

    pub fn get(&self, id: &str) -> Result<Arc<dyn EmulatorBackend>> {
        self.backends
            .iter()
            .find(|b| b.id() == id)
            .cloned()
            .ok_or_else(|| SummError::NotFound(format!("emulator backend {id}")))
    }

    pub fn all(&self) -> &[Arc<dyn EmulatorBackend>] {
        &self.backends
    }

    pub fn discover_all(&self, env: &HostEnv) -> Vec<EmulatorInstall> {
        let mut out = Vec::new();
        for b in &self.backends {
            out.extend(b.discover(env));
        }
        out
    }
}

/// Stable identifier for an installation location.
pub fn install_id(backend: &str, location: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(backend.as_bytes());
    h.update([0]);
    h.update(location.to_lowercase().as_bytes());
    format!("{backend}-{}", &hex::encode(h.finalize())[..12])
}
