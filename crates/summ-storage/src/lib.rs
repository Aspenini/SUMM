//! Abstract storage interface.
//!
//! The backend never touches emulator data through raw filesystem paths. Every read and
//! write goes through [`Storage`], addressed with validated [`StoragePath`]s relative to a
//! storage root. Desktop uses [`LocalStorage`]; Android implements the same trait on top of
//! Storage Access Framework content URIs (see `summ-ffi`).

mod local;
mod memory;
pub mod ops;
mod prefixed;

use std::io::{Read, Write};
use std::sync::Arc;

pub use local::LocalStorage;
pub use memory::MemoryStorage;
pub use prefixed::PrefixedStorage;
use summ_core::{Result, StoragePath};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryMeta {
    pub kind: EntryKind,
    pub size: u64,
    /// Seconds since the Unix epoch, when known.
    pub modified: Option<i64>,
}

impl EntryMeta {
    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Dir
    }
    pub fn is_file(&self) -> bool {
        self.kind == EntryKind::File
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub meta: EntryMeta,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageStatus {
    pub readable: bool,
    pub writable: bool,
    pub free_bytes: Option<u64>,
    pub message: String,
}

/// A writer that must be explicitly finished; dropping without `finish` may leave a
/// partially written file, which callers treat as failed and clean up.
pub trait StorageWriter: Write + Send {
    fn finish(self: Box<Self>) -> Result<()>;
}

/// Storage operations used by the installer, framework manager and library.
///
/// Semantics every implementation must provide:
/// * `open_write` creates missing parent directories and truncates existing files.
/// * `rename` fails if the destination exists; it may move across directories.
/// * `remove_dir` only removes empty directories.
/// * Symbolic links are never followed outside the storage root.
pub trait Storage: Send + Sync {
    /// Human-readable description of the storage location (for diagnostics).
    fn describe(&self) -> String;
    /// Verifies the storage is reachable and writable.
    fn check(&self) -> Result<StorageStatus>;
    fn metadata(&self, path: &StoragePath) -> Result<Option<EntryMeta>>;
    fn list_dir(&self, path: &StoragePath) -> Result<Vec<DirEntry>>;
    fn create_dir_all(&self, path: &StoragePath) -> Result<()>;
    fn open_read(&self, path: &StoragePath) -> Result<Box<dyn Read + Send>>;
    fn open_write(&self, path: &StoragePath) -> Result<Box<dyn StorageWriter>>;
    fn rename(&self, from: &StoragePath, to: &StoragePath) -> Result<()>;
    fn remove_file(&self, path: &StoragePath) -> Result<()>;
    fn remove_dir(&self, path: &StoragePath) -> Result<()>;
    fn remove_dir_all(&self, path: &StoragePath) -> Result<()>;
    fn free_space(&self) -> Option<u64>;
}

pub type SharedStorage = Arc<dyn Storage>;
