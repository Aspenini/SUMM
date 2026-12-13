//! Mod installation: classification of archive contents, install planning with conflict
//! and ownership checks, journaled transactions with rollback and crash recovery, and the
//! mod library (enable/disable, uninstall, verify, adopt, conflicts).
//!
//! Safety rules enforced here:
//! * only files listed in an install plan are written; nothing is extracted blindly;
//! * files SUMM does not own are never deleted: when the user confirms replacing them they
//!   are moved to `.summ/replaced/<transaction>`;
//! * a file owned by another mod is preserved and restored when the overwriting mod is
//!   uninstalled;
//! * every change is journaled before it happens, so an interrupted operation is rolled back
//!   on the next start.

pub mod arcropolis;
pub mod classify;
pub mod library;
pub mod plan;
pub mod txn;

use summ_core::StoragePath;
use summ_database::Database;
use summ_emulators::ModLayout;
use summ_storage::Storage;

pub use classify::{ClassifyOptions, Classification, FileMapping, classify, folder_name};
pub use library::{UnmanagedItem, UnmanagedKind};
pub use plan::{InstallOutcome, InstallPlan, InstallRequest, PlanItem, Prior, SourceTree, execute_install, plan_install};
pub use txn::{Txn, recover};

/// Directory for unmanaged files the user agreed to replace.
pub const REPLACED_DIR: &str = ".summ/replaced";
/// Directory for files of an uninstalled mod that had been changed after installation;
/// they are kept here instead of being deleted.
pub const KEPT_DIR: &str = ".summ/kept";
/// Directory for mod files that another mod overwrote.
pub const SHADOW_DIR: &str = ".summ/shadowed";
/// Root of SUMM's own data on the SD card.
pub const SUMM_DIR: &str = ".summ";

/// Progress callback: `(done, total)`; return `false` to cancel.
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64) -> bool;

/// Everything an installer operation needs for one emulator's SD card.
#[derive(Clone, Copy)]
pub struct InstallContext<'a> {
    /// Storage rooted at the emulator's SD card (`sdmc`).
    pub storage: &'a dyn Storage,
    pub db: &'a Database,
    pub emulator_id: &'a str,
    pub layout: &'a ModLayout,
}

impl InstallContext<'_> {
    /// The directory empty-directory pruning must stop at for `path`: standard layout
    /// directories are kept even when empty.
    pub(crate) fn prune_stop(&self, path: &StoragePath) -> StoragePath {
        let summ = StoragePath::parse(SUMM_DIR).expect("static path");
        for stop in [&self.layout.arc_mods_dir, &self.layout.plugins_dir, &self.layout.exefs_dir, &self.layout.romfs_dir, &self.layout.contents_dir, &summ] {
            if path.starts_with(stop) && path != stop {
                return stop.clone();
            }
        }
        StoragePath::root()
    }

    /// Location of a disabled mod's file in the stash.
    pub(crate) fn stash_path(&self, mod_id: &str, path: &StoragePath) -> summ_core::Result<StoragePath> {
        Ok(StoragePath::parse(summ_core::SUMM_STASH_DIR)?.join(mod_id)?.join_path(path))
    }
}

pub(crate) fn sp(s: &str) -> summ_core::Result<StoragePath> {
    StoragePath::parse(s)
}
