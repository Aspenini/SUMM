//! The SUMM engine: one facade over every backend crate. The desktop frontend links it
//! directly; the Android frontend reaches it through `summ-ffi` (UniFFI). Both therefore use
//! the same logic and data models.
//!
//! All methods are blocking and thread-safe; frontends call them from background threads.
//! Network work runs on an internal Tokio runtime. Changes are announced through
//! [`EventListener`].

pub mod diagnostics;
mod discover;
mod emulator;
mod frameworks;
mod install;
mod library;
mod manifests;
mod profiles;

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::{Mutex, RwLock};
use summ_compatibility::ManifestSet;
use summ_core::model::{AppSettings, EmulatorInstall, EngineEvent};
use summ_core::{OsKind, Result, SummError};
use summ_database::Database;
use summ_downloads::DownloadManager;
use summ_emulators::{EmulatorBackend, EmulatorRegistry, ModLayout};
use summ_gamebanana::{FrameworkHint, GameBananaClient};
use summ_github::{CachedHttp, GithubClient};
use summ_installer::InstallContext;
use summ_storage::SharedStorage;

pub use summ_core;
pub use summ_emulators::AndroidTarget;
pub use summ_gamebanana::IndexSort;
pub use summ_installer::{UnmanagedItem, UnmanagedKind};
pub use summ_platform::{AppPaths, HostEnv};
#[cfg(not(target_os = "android"))]
pub use summ_platform::open_external;
pub use summ_storage;

/// Receives engine events (download progress, task progress, library changes).
pub trait EventListener: Send + Sync {
    fn on_event(&self, event: EngineEvent);
}

/// Opens storage the engine cannot open by itself (Android Storage Access Framework trees).
pub trait StorageFactory: Send + Sync {
    /// Returns storage rooted at the granted tree.
    fn open_tree(&self, tree_uri: &str) -> Result<SharedStorage>;
}

pub struct EngineConfig {
    pub paths: AppPaths,
    pub os: OsKind,
}

#[derive(Clone)]
pub(crate) struct Active {
    pub install: EmulatorInstall,
    pub backend: Arc<dyn EmulatorBackend>,
    pub sdmc: SharedStorage,
    /// Storage rooted at the emulator data directory, when reachable that way (Android).
    pub data_root: Option<SharedStorage>,
    pub layout: ModLayout,
}

pub struct Engine {
    pub(crate) rt: tokio::runtime::Runtime,
    pub(crate) db: Arc<Database>,
    pub(crate) paths: AppPaths,
    pub(crate) os: OsKind,
    pub(crate) manifests: RwLock<Arc<ManifestSet>>,
    pub(crate) manifest_source: RwLock<String>,
    pub(crate) registry: RwLock<EmulatorRegistry>,
    pub(crate) http: Arc<CachedHttp>,
    pub(crate) github: GithubClient,
    pub(crate) gb: GameBananaClient,
    pub(crate) downloads: DownloadManager,
    pub(crate) storage_factory: Option<Arc<dyn StorageFactory>>,
    pub(crate) active: RwLock<Option<Active>>,
    pub(crate) active_error: RwLock<Option<String>>,
    pub(crate) listener: Arc<RwLock<Option<Arc<dyn EventListener>>>>,
    pub(crate) plans: Mutex<HashMap<String, install::PendingPlan>>,
    pub(crate) settings: RwLock<AppSettings>,
    /// Serializes operations that change the SD card.
    pub(crate) op_lock: Mutex<()>,
}

const SETTINGS_KEY: &str = "settings";

impl Engine {
    pub fn new(config: EngineConfig, storage_factory: Option<Arc<dyn StorageFactory>>) -> Result<Arc<Engine>> {
        config.paths.ensure()?;
        let db = Arc::new(Database::open(&config.paths.database_path())?);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("summ-net")
            .enable_all()
            .build()
            .map_err(|e| SummError::Other(format!("could not start the runtime: {e}")))?;

        let (manifests, source) = manifests::load(&db)?;
        let registry = EmulatorRegistry::with_builtin(&manifests);
        let client = summ_github::build_client()?;
        let http = Arc::new(CachedHttp::new(client.clone(), db.clone()));
        let github = GithubClient::new(http.clone());
        let hints = manifests
            .frameworks
            .frameworks
            .iter()
            .map(|f| FrameworkHint { id: f.id.clone(), name: f.name.clone(), repository: f.repository.clone() })
            .collect();
        let gb = GameBananaClient::new(http.clone(), config.paths.thumbnails_dir.clone(), hints);
        let settings: AppSettings = db.get_json(SETTINGS_KEY)?.unwrap_or_default();
        let downloads = DownloadManager::new(client, db.clone(), config.paths.downloads_dir.clone(), rt.handle().clone(), settings.max_concurrent_downloads)?;

        let listener: Arc<RwLock<Option<Arc<dyn EventListener>>>> = Arc::new(RwLock::new(None));
        {
            let l = listener.clone();
            downloads.set_listener(Arc::new(move |v| {
                if let Some(l) = l.read().clone() {
                    l.on_event(EngineEvent::DownloadChanged { download: v.clone() });
                }
            }));
        }

        let engine = Arc::new(Engine {
            rt,
            db,
            paths: config.paths,
            os: config.os,
            manifests: RwLock::new(Arc::new(manifests)),
            manifest_source: RwLock::new(source),
            registry: RwLock::new(registry),
            http,
            github,
            gb,
            downloads,
            storage_factory,
            active: RwLock::new(None),
            active_error: RwLock::new(None),
            listener,
            plans: Mutex::new(HashMap::new()),
            settings: RwLock::new(settings),
            op_lock: Mutex::new(()),
        });
        engine.restore_active();
        Ok(engine)
    }

    pub fn set_listener(&self, l: Arc<dyn EventListener>) {
        *self.listener.write() = Some(l);
    }

    pub(crate) fn emit(&self, e: EngineEvent) {
        if let Some(l) = self.listener.read().clone() {
            l.on_event(e);
        }
    }

    pub(crate) fn progress(&self, task: &str, label: &str, done: u64, total: u64, message: &str) {
        self.emit(EngineEvent::TaskProgress { task_id: task.into(), label: label.into(), done, total, message: message.into() });
    }

    pub fn os(&self) -> OsKind {
        self.os
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub(crate) fn manifests(&self) -> Arc<ManifestSet> {
        self.manifests.read().clone()
    }

    pub(crate) fn active(&self) -> Result<Active> {
        self.active.read().clone().ok_or_else(|| match self.active_error.read().clone() {
            Some(e) => SummError::StorageUnavailable(e),
            None => SummError::InvalidInput("choose an emulator in Emulator Setup first".into()),
        })
    }

    /// Runs `f` with an installer context for the active emulator.
    pub(crate) fn with_ctx<T>(&self, f: impl FnOnce(InstallContext<'_>) -> Result<T>) -> Result<T> {
        let a = self.active()?;
        let ctx = InstallContext { storage: a.sdmc.as_ref(), db: &self.db, emulator_id: &a.install.id, layout: &a.layout };
        f(ctx)
    }

    /// Like [`with_ctx`](Self::with_ctx), serialized with other SD card changes.
    pub(crate) fn with_ctx_mut<T>(&self, f: impl FnOnce(InstallContext<'_>) -> Result<T>) -> Result<T> {
        let _g = self.op_lock.lock();
        self.with_ctx(f)
    }

    // ---------------------------------------------------------------- settings

    pub fn settings(&self) -> AppSettings {
        self.settings.read().clone()
    }

    pub fn set_settings(&self, s: AppSettings) -> Result<()> {
        if let Some(u) = &s.remote_manifest_url {
            if !u.is_empty() && !u.starts_with("https://") {
                return Err(SummError::InvalidInput("the manifest URL must use HTTPS".into()));
            }
        }
        self.db.set_json(SETTINGS_KEY, &s)?;
        self.downloads.set_max_concurrent(s.max_concurrent_downloads);
        *self.settings.write() = s;
        Ok(())
    }

    /// Housekeeping: old downloads, HTTP cache and thumbnails.
    pub fn cleanup(&self) -> Result<String> {
        let days = self.settings().keep_completed_downloads_days;
        let d = self.downloads.cleanup(days)?;
        let c = self.db.cache_prune(summ_core::now_unix() - 30 * 86_400)?;
        let t = self.gb.prune_thumbnails(30 * 86_400)?;
        Ok(format!("Removed {d} old download(s), {c} cached response(s) and {t} thumbnail(s)."))
    }
}
