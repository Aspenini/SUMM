//! UniFFI bindings of the SUMM engine.
//!
//! The Android app uses exactly the engine the desktop app uses; this crate only adapts
//! types that are not FFI-friendly and provides Storage Access Framework storage.

uniffi::setup_scaffolding!("summ");

mod logcat;
pub mod saf;

use std::sync::Arc;

use summ_core::SummError;
use summ_core::model::*;
use summ_engine::{AppPaths, Engine, EngineConfig, EventListener, StorageFactory};
use summ_storage::SharedStorage;

pub use saf::{SafBridge, SafEntry, SafError, TreeStorage};

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SummFfiError {
    /// `kind` is the stable category from the engine (`network`, `conflict`, `not_found`...).
    #[error("{detail}")]
    Failed { kind: String, detail: String },
}

impl From<SummError> for SummFfiError {
    fn from(e: SummError) -> Self {
        SummFfiError::Failed { kind: e.kind().to_string(), detail: e.to_string() }
    }
}

type R<T> = std::result::Result<T, SummFfiError>;

/// Receives engine events (download progress, task progress, library changes). Called on
/// engine threads; implementations must hand work over to the UI thread themselves.
#[uniffi::export(with_foreign)]
pub trait EngineListener: Send + Sync {
    fn on_event(&self, event: EngineEvent);
}

struct ListenerAdapter(Arc<dyn EngineListener>);

impl EventListener for ListenerAdapter {
    fn on_event(&self, event: EngineEvent) {
        self.0.on_event(event);
    }
}

struct BridgeFactory(Arc<dyn SafBridge>);

impl StorageFactory for BridgeFactory {
    fn open_tree(&self, tree_uri: &str) -> summ_core::Result<SharedStorage> {
        Ok(Arc::new(TreeStorage::new(saf::BridgeOps { bridge: self.0.clone(), tree_uri: tree_uri.to_string() })))
    }
}

/// An emulator SUMM can reach on Android, with what the app needs to ask for access.
#[derive(Clone, Debug, uniffi::Record)]
pub struct AndroidTargetInfo {
    pub backend_id: String,
    pub package: String,
    pub variant: String,
    pub documents_authority: String,
    pub root_document_id: String,
    pub sdmc_subpath: String,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct InstallResult {
    pub installed: InstalledModView,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct UnmanagedEntry {
    pub path: String,
    pub is_plugin: bool,
    pub file_count: u64,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, uniffi::Enum)]
pub enum CategorySort {
    Newest,
    Updated,
    MostDownloaded,
    MostLiked,
    MostViewed,
    MostCommented,
}

impl From<CategorySort> for summ_engine::IndexSort {
    fn from(s: CategorySort) -> Self {
        use summ_engine::IndexSort as I;
        match s {
            CategorySort::Newest => I::Newest,
            CategorySort::Updated => I::Updated,
            CategorySort::MostDownloaded => I::MostDownloaded,
            CategorySort::MostLiked => I::MostLiked,
            CategorySort::MostViewed => I::MostViewed,
            CategorySort::MostCommented => I::MostCommented,
        }
    }
}

#[derive(uniffi::Object)]
pub struct SummEngine {
    inner: Arc<Engine>,
}

#[uniffi::export]
impl SummEngine {
    /// Opens (or creates) SUMM's database under `data_dir`. `bridge` gives access to
    /// document trees the user granted.
    #[uniffi::constructor]
    pub fn new(data_dir: String, cache_dir: String, bridge: Arc<dyn SafBridge>) -> R<Arc<Self>> {
        logcat::init();
        let paths = AppPaths::from_roots(data_dir, cache_dir);
        let inner = Engine::new(EngineConfig { paths, os: summ_core::OsKind::Android }, Some(Arc::new(BridgeFactory(bridge))))?;
        Ok(Arc::new(SummEngine { inner }))
    }

    pub fn set_listener(&self, listener: Arc<dyn EngineListener>) {
        self.inner.set_listener(Arc::new(ListenerAdapter(listener)));
    }

    // ----------------------------------------------------------------- settings & setup

    pub fn settings(&self) -> AppSettings {
        self.inner.settings()
    }
    pub fn set_settings(&self, settings: AppSettings) -> R<()> {
        Ok(self.inner.set_settings(settings)?)
    }
    pub fn setup_state(&self) -> SetupState {
        self.inner.setup_state()
    }
    pub fn complete_setup(&self) -> R<()> {
        Ok(self.inner.complete_setup()?)
    }
    pub fn reset_setup(&self) -> R<()> {
        Ok(self.inner.reset_setup()?)
    }
    pub fn cleanup(&self) -> R<String> {
        Ok(self.inner.cleanup()?)
    }
    pub fn manifest_revision(&self) -> u64 {
        self.inner.manifest_revision()
    }
    pub fn manifest_source(&self) -> String {
        self.inner.manifest_source()
    }
    pub fn refresh_manifests(&self) -> R<u64> {
        Ok(self.inner.refresh_manifests()?)
    }

    // ----------------------------------------------------------------- emulators

    pub fn emulator_backends(&self) -> Vec<EmulatorBackendInfo> {
        self.inner.emulator_backends()
    }
    pub fn android_targets(&self) -> Vec<AndroidTargetInfo> {
        self.inner
            .android_targets()
            .into_iter()
            .map(|(backend_id, t)| AndroidTargetInfo {
                backend_id,
                package: t.package,
                variant: t.variant,
                documents_authority: t.documents_authority,
                root_document_id: t.root_document_id,
                sdmc_subpath: t.sdmc_subpath,
            })
            .collect()
    }
    pub fn emulator_from_android_tree(&self, backend_id: String, package: String, tree_uri: String, version_name: Option<String>) -> R<EmulatorInstall> {
        Ok(self.inner.emulator_from_android_tree(&backend_id, &package, &tree_uri, version_name)?)
    }
    pub fn set_active_emulator(&self, install: EmulatorInstall) -> R<SetupState> {
        Ok(self.inner.set_active_emulator(install)?)
    }
    pub fn active_emulator(&self) -> Option<EmulatorInstall> {
        self.inner.active_emulator()
    }
    pub fn saved_emulators(&self) -> Vec<EmulatorInstall> {
        self.inner.saved_emulators()
    }
    pub fn game_version(&self) -> R<GameVersionDetection> {
        Ok(self.inner.game_version()?)
    }
    pub fn set_game_version(&self, version: Option<String>) -> R<()> {
        Ok(self.inner.set_game_version(version)?)
    }
    pub fn known_game_versions(&self) -> Vec<String> {
        self.inner.known_game_versions()
    }
    pub fn emulator_notes(&self) -> Vec<String> {
        self.inner.emulator_notes()
    }
    pub fn setup_instructions(&self, backend_id: String) -> Vec<String> {
        self.inner.setup_instructions(&backend_id)
    }

    // ----------------------------------------------------------------- frameworks

    pub fn framework_status(&self) -> R<Vec<FrameworkStatus>> {
        Ok(self.inner.framework_status()?)
    }
    pub fn resolve_setup(&self, mode: SetupMode, selections: Vec<FrameworkSelection>, extra: Vec<String>) -> R<ResolvedSetup> {
        Ok(self.inner.resolve_setup(mode, selections, extra)?)
    }
    pub fn install_frameworks(&self, candidates: Vec<FrameworkCandidate>, replace_manual: bool) -> R<Vec<String>> {
        Ok(self.inner.install_frameworks(candidates, replace_manual)?)
    }
    pub fn uninstall_framework(&self, framework_id: String) -> R<Vec<String>> {
        Ok(self.inner.uninstall_framework(&framework_id)?)
    }
    pub fn repair_framework(&self, framework_id: String) -> R<Vec<String>> {
        Ok(self.inner.repair_framework(&framework_id)?)
    }

    // ----------------------------------------------------------------- GameBanana

    pub fn gb_feed(&self, feed: GbFeed, page: u32) -> R<GbPage> {
        Ok(self.inner.gb_feed(feed, page)?)
    }
    pub fn gb_category(&self, category_id: u64, sort: CategorySort, page: u32) -> R<GbPage> {
        Ok(self.inner.gb_category(category_id, sort.into(), page)?)
    }
    pub fn gb_search(&self, query: String, page: u32) -> R<GbPage> {
        Ok(self.inner.gb_search(&query, page)?)
    }
    pub fn gb_categories(&self) -> R<Vec<GbCategory>> {
        Ok(self.inner.gb_categories()?)
    }
    pub fn gb_mod(&self, id: u64) -> R<GbModDetails> {
        Ok(self.inner.gb_mod(id)?)
    }
    pub fn gb_file_listing(&self, file_id: u64) -> R<Vec<String>> {
        Ok(self.inner.gb_file_listing(file_id)?)
    }
    /// Local path of a cached GameBanana image.
    pub fn gb_image(&self, url: String) -> R<String> {
        Ok(self.inner.gb_image(&url)?)
    }

    // ----------------------------------------------------------------- downloads

    pub fn download_gb_file(&self, mod_id: u64, file_id: u64) -> R<DownloadView> {
        Ok(self.inner.download_gb_file(mod_id, file_id)?)
    }
    pub fn downloads(&self) -> Vec<DownloadView> {
        self.inner.downloads()
    }
    pub fn pause_download(&self, id: String) -> R<()> {
        Ok(self.inner.pause_download(&id)?)
    }
    pub fn resume_download(&self, id: String) -> R<()> {
        Ok(self.inner.resume_download(&id)?)
    }
    pub fn cancel_download(&self, id: String) -> R<()> {
        Ok(self.inner.cancel_download(&id)?)
    }
    pub fn remove_download(&self, id: String, delete_file: bool) -> R<()> {
        Ok(self.inner.remove_download(&id, delete_file)?)
    }

    // ----------------------------------------------------------------- installs

    pub fn plan_download(&self, download_id: String) -> R<InstallPlanView> {
        Ok(self.inner.plan_download(&download_id)?)
    }
    /// Plans an install from a file the app copied into its cache (for example an archive
    /// the user picked with the system file picker).
    pub fn plan_local(&self, path: String, name: Option<String>) -> R<InstallPlanView> {
        Ok(self.inner.plan_local(&path, name)?)
    }
    pub fn relayout(&self, plan_id: String, layout: Vec<LayoutEntry>, name: Option<String>) -> R<InstallPlanView> {
        Ok(self.inner.relayout(&plan_id, layout, name)?)
    }
    pub fn discard_plan(&self, plan_id: String) {
        self.inner.discard_plan(&plan_id)
    }
    pub fn execute_plan(&self, plan_id: String, confirmed: bool) -> R<InstallResult> {
        let (installed, warnings) = self.inner.execute_plan(&plan_id, confirmed)?;
        Ok(InstallResult { installed, warnings })
    }

    // ----------------------------------------------------------------- library

    pub fn mods(&self) -> R<Vec<InstalledModView>> {
        Ok(self.inner.mods()?)
    }
    pub fn mod_info(&self, id: String) -> R<InstalledModView> {
        Ok(self.inner.mod_info(&id)?)
    }
    pub fn mod_files(&self, id: String, deep: bool) -> R<Vec<ModFileView>> {
        Ok(self.inner.mod_files(&id, deep)?)
    }
    pub fn set_mod_enabled(&self, id: String, enabled: bool) -> R<Vec<String>> {
        Ok(self.inner.set_mod_enabled(&id, enabled)?)
    }
    pub fn uninstall_mod(&self, id: String) -> R<Vec<String>> {
        Ok(self.inner.uninstall_mod(&id)?)
    }
    pub fn set_mod_notes(&self, id: String, notes: Option<String>) -> R<()> {
        Ok(self.inner.set_mod_notes(&id, notes)?)
    }
    pub fn rename_mod(&self, id: String, name: String) -> R<()> {
        Ok(self.inner.rename_mod(&id, &name)?)
    }
    pub fn conflicts(&self) -> R<Vec<ConflictView>> {
        Ok(self.inner.conflicts()?)
    }
    pub fn relations(&self, mod_id: String) -> R<Vec<ModRelationView>> {
        Ok(self.inner.relations(&mod_id)?)
    }
    pub fn add_relation(&self, mod_id: String, kind: RelationKind, target_mod_id: String, detail: Option<String>) -> R<i64> {
        Ok(self.inner.add_relation(&mod_id, kind, &target_mod_id, detail)?)
    }
    pub fn remove_relation(&self, id: i64) -> R<()> {
        Ok(self.inner.remove_relation(id)?)
    }
    pub fn scan_unmanaged(&self) -> R<Vec<UnmanagedEntry>> {
        Ok(self
            .inner
            .scan_unmanaged()?
            .into_iter()
            .map(|u| UnmanagedEntry { path: u.path, is_plugin: matches!(u.kind, summ_engine::UnmanagedKind::Plugin), file_count: u.file_count, bytes: u.bytes })
            .collect())
    }
    pub fn adopt(&self, path: String, name: Option<String>) -> R<String> {
        Ok(self.inner.adopt(&path, name)?)
    }
    pub fn check_updates(&self) -> R<u32> {
        Ok(self.inner.check_updates()?)
    }
    pub fn download_update(&self, mod_id: String) -> R<DownloadView> {
        Ok(self.inner.download_update(&mod_id)?)
    }

    // ----------------------------------------------------------------- profiles

    pub fn profiles(&self) -> R<Vec<ProfileView>> {
        Ok(self.inner.profiles()?)
    }
    pub fn create_profile(&self, name: String, description: Option<String>, arc_workspace: Option<String>) -> R<ProfileView> {
        Ok(self.inner.create_profile(&name, description, arc_workspace)?)
    }
    pub fn update_profile(&self, view: ProfileView) -> R<ProfileView> {
        Ok(self.inner.update_profile(view)?)
    }
    pub fn delete_profile(&self, id: String) -> R<()> {
        Ok(self.inner.delete_profile(&id)?)
    }
    pub fn apply_profile(&self, id: String) -> R<ProfileApplyReport> {
        Ok(self.inner.apply_profile(&id)?)
    }
    pub fn export_profile(&self, id: String) -> R<String> {
        Ok(self.inner.export_profile(&id)?)
    }
    pub fn import_profile(&self, json: String) -> R<ProfileImportResult> {
        Ok(self.inner.import_profile(&json)?)
    }
    pub fn add_mod_to_profile(&self, profile_id: String, mod_id: String) -> R<()> {
        Ok(self.inner.add_mod_to_profile(&profile_id, &mod_id)?)
    }

    // ----------------------------------------------------------------- diagnostics

    pub fn diagnostics(&self) -> DiagnosticsReport {
        self.inner.diagnostics()
    }
    pub fn export_diagnostics(&self) -> String {
        self.inner.export_diagnostics()
    }

    /// Runs the storage proof of concept against a granted tree: create, write, read back,
    /// rename, move and delete inside a scratch folder. Returns one line per step.
    pub fn storage_self_test(&self, tree_uri: String, bridge: Arc<dyn SafBridge>) -> Vec<String> {
        saf::self_test(Arc::new(TreeStorage::new(saf::BridgeOps { bridge, tree_uri })))
    }
}
