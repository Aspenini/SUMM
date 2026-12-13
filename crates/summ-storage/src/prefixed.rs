use std::io::Read;

use summ_core::{Result, StoragePath};

use crate::{DirEntry, EntryMeta, SharedStorage, Storage, StorageStatus, StorageWriter};

/// Exposes a sub-directory of another storage as its own root. Used when an Android
/// tree grant covers the emulator's whole user directory but the backend operates on its
/// `sdmc` sub-directory.
pub struct PrefixedStorage {
    inner: SharedStorage,
    prefix: StoragePath,
}

impl PrefixedStorage {
    pub fn new(inner: SharedStorage, prefix: StoragePath) -> Self {
        PrefixedStorage { inner, prefix }
    }

    fn map(&self, p: &StoragePath) -> StoragePath {
        self.prefix.join_path(p)
    }
}

impl Storage for PrefixedStorage {
    fn describe(&self) -> String {
        format!("{}/{}", self.inner.describe(), self.prefix)
    }
    fn check(&self) -> Result<StorageStatus> {
        let mut status = self.inner.check()?;
        if status.readable && self.inner.metadata(&self.prefix)?.is_none() {
            status.message = format!("{} does not contain {}", self.inner.describe(), self.prefix);
        }
        Ok(status)
    }
    fn metadata(&self, path: &StoragePath) -> Result<Option<EntryMeta>> {
        self.inner.metadata(&self.map(path))
    }
    fn list_dir(&self, path: &StoragePath) -> Result<Vec<DirEntry>> {
        self.inner.list_dir(&self.map(path))
    }
    fn create_dir_all(&self, path: &StoragePath) -> Result<()> {
        self.inner.create_dir_all(&self.map(path))
    }
    fn open_read(&self, path: &StoragePath) -> Result<Box<dyn Read + Send>> {
        self.inner.open_read(&self.map(path))
    }
    fn open_write(&self, path: &StoragePath) -> Result<Box<dyn StorageWriter>> {
        self.inner.open_write(&self.map(path))
    }
    fn rename(&self, from: &StoragePath, to: &StoragePath) -> Result<()> {
        self.inner.rename(&self.map(from), &self.map(to))
    }
    fn remove_file(&self, path: &StoragePath) -> Result<()> {
        self.inner.remove_file(&self.map(path))
    }
    fn remove_dir(&self, path: &StoragePath) -> Result<()> {
        if path.is_root() {
            return Err(summ_core::SummError::Storage("refusing to remove the storage root".into()));
        }
        self.inner.remove_dir(&self.map(path))
    }
    fn remove_dir_all(&self, path: &StoragePath) -> Result<()> {
        if path.is_root() {
            return Err(summ_core::SummError::Storage("refusing to remove the storage root".into()));
        }
        self.inner.remove_dir_all(&self.map(path))
    }
    fn free_space(&self) -> Option<u64> {
        self.inner.free_space()
    }
}
