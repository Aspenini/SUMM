//! Storage Access Framework storage.
//!
//! The Android app implements [`SafBridge`] with `DocumentsContract` calls on a granted
//! tree URI. Bulk data never crosses the FFI boundary: the bridge hands over a detached file
//! descriptor (`ParcelFileDescriptor.detachFd()`) and Rust reads or writes it directly.
//!
//! [`TreeStorage`] turns the bridge's thin operations into the [`Storage`] contract. It does
//! not trust provider behaviour it does not need to: Eden's `DocumentProvider` (checked
//! against its source) gives a conflicting name a " (1)" suffix in `createDocument`,
//! overwrites silently in `renameDocument`, only deletes empty directories, and implements
//! `moveDocument` as a single-file copy. So existence is checked before every create and
//! rename, directories are deleted bottom-up, and directory moves to another parent fall
//! back to copy-then-delete.

use std::io::{Read, Write};
use std::sync::Arc;

use summ_core::{Result, StoragePath, SummError};
use summ_storage::{DirEntry, EntryKind, EntryMeta, Storage, StorageStatus, StorageWriter};

/// Entry metadata reported by the bridge.
#[derive(Clone, Debug, uniffi::Record)]
pub struct SafEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Milliseconds since the Unix epoch (`COLUMN_LAST_MODIFIED`), when known.
    pub modified_ms: Option<i64>,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SafError {
    #[error("{detail}")]
    NotFound { detail: String },
    #[error("{detail}")]
    Failed { detail: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for SafError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        SafError::Failed { detail: e.reason }
    }
}

fn map(e: SafError) -> SummError {
    match e {
        SafError::NotFound { detail } => SummError::NotFound(detail),
        SafError::Failed { detail } => SummError::Storage(detail),
    }
}

/// Operations on one granted document tree, implemented in Kotlin. Paths are relative to
/// the tree root, `/`-separated, already validated; the empty string is the root.
#[uniffi::export(with_foreign)]
pub trait SafBridge: Send + Sync {
    /// Metadata of the entry at `path`, or `None` when it does not exist.
    fn stat(&self, tree_uri: String, path: String) -> std::result::Result<Option<SafEntry>, SafError>;
    fn list(&self, tree_uri: String, path: String) -> std::result::Result<Vec<SafEntry>, SafError>;
    /// Creates `name` in the existing directory `parent`. Returns the name the provider used.
    fn create(&self, tree_uri: String, parent: String, name: String, is_dir: bool) -> std::result::Result<String, SafError>;
    /// Opens an existing file and returns a detached file descriptor. `mode` is `r` or `wt`.
    fn open_fd(&self, tree_uri: String, path: String, mode: String) -> std::result::Result<i32, SafError>;
    /// Renames in place (same parent). Returns the resulting name.
    fn rename(&self, tree_uri: String, path: String, new_name: String) -> std::result::Result<String, SafError>;
    /// Moves to another parent with `DocumentsContract.moveDocument`. Returns `false` when
    /// the provider does not support moving this entry.
    fn move_to(&self, tree_uri: String, path: String, new_parent: String) -> std::result::Result<bool, SafError>;
    /// Deletes one entry (a file or an empty directory).
    fn delete(&self, tree_uri: String, path: String) -> std::result::Result<(), SafError>;
    /// Free bytes on the volume, when the provider reports them.
    fn free_space(&self, tree_uri: String) -> Option<u64>;
}

/// Low-level tree operations with readers and writers. Implemented over [`SafBridge`] on
/// Android and by an in-memory fake in tests.
pub trait TreeOps: Send + Sync {
    fn describe(&self) -> String;
    fn stat(&self, path: &str) -> Result<Option<SafEntry>>;
    fn list(&self, path: &str) -> Result<Vec<SafEntry>>;
    fn create(&self, parent: &str, name: &str, is_dir: bool) -> Result<String>;
    fn reader(&self, path: &str) -> Result<Box<dyn Read + Send>>;
    fn writer(&self, path: &str) -> Result<Box<dyn Write + Send>>;
    fn rename(&self, path: &str, new_name: &str) -> Result<String>;
    fn move_to(&self, path: &str, new_parent: &str) -> Result<bool>;
    fn delete(&self, path: &str) -> Result<()>;
    fn free_space(&self) -> Option<u64>;
}

pub struct BridgeOps {
    pub bridge: Arc<dyn SafBridge>,
    pub tree_uri: String,
}

#[cfg(unix)]
fn fd_file(fd: i32) -> Result<std::fs::File> {
    use std::os::fd::FromRawFd;
    if fd < 0 {
        return Err(SummError::Storage("the document provider returned no file descriptor".into()));
    }
    // SAFETY: the bridge detached this descriptor from its ParcelFileDescriptor and gave up
    // ownership, so the File becomes its sole owner and closes it on drop.
    Ok(unsafe { std::fs::File::from_raw_fd(fd) })
}

#[cfg(not(unix))]
fn fd_file(_fd: i32) -> Result<std::fs::File> {
    Err(SummError::Unsupported("file descriptors from a document provider are only available on Android".into()))
}

impl TreeOps for BridgeOps {
    fn describe(&self) -> String {
        format!("Android document tree {}", self.tree_uri)
    }
    fn stat(&self, path: &str) -> Result<Option<SafEntry>> {
        self.bridge.stat(self.tree_uri.clone(), path.into()).map_err(map)
    }
    fn list(&self, path: &str) -> Result<Vec<SafEntry>> {
        self.bridge.list(self.tree_uri.clone(), path.into()).map_err(map)
    }
    fn create(&self, parent: &str, name: &str, is_dir: bool) -> Result<String> {
        self.bridge.create(self.tree_uri.clone(), parent.into(), name.into(), is_dir).map_err(map)
    }
    fn reader(&self, path: &str) -> Result<Box<dyn Read + Send>> {
        let fd = self.bridge.open_fd(self.tree_uri.clone(), path.into(), "r".into()).map_err(map)?;
        Ok(Box::new(fd_file(fd)?))
    }
    fn writer(&self, path: &str) -> Result<Box<dyn Write + Send>> {
        let fd = self.bridge.open_fd(self.tree_uri.clone(), path.into(), "wt".into()).map_err(map)?;
        Ok(Box::new(fd_file(fd)?))
    }
    fn rename(&self, path: &str, new_name: &str) -> Result<String> {
        self.bridge.rename(self.tree_uri.clone(), path.into(), new_name.into()).map_err(map)
    }
    fn move_to(&self, path: &str, new_parent: &str) -> Result<bool> {
        self.bridge.move_to(self.tree_uri.clone(), path.into(), new_parent.into()).map_err(map)
    }
    fn delete(&self, path: &str) -> Result<()> {
        self.bridge.delete(self.tree_uri.clone(), path.into()).map_err(map)
    }
    fn free_space(&self) -> Option<u64> {
        self.bridge.free_space(self.tree_uri.clone())
    }
}

pub struct TreeStorage<T: TreeOps> {
    ops: T,
}

fn meta(e: &SafEntry) -> EntryMeta {
    EntryMeta { kind: if e.is_dir { EntryKind::Dir } else { EntryKind::File }, size: if e.is_dir { 0 } else { e.size }, modified: e.modified_ms.map(|m| m / 1000) }
}

fn parent_and_name(path: &StoragePath) -> Result<(StoragePath, String)> {
    let parent = path.parent().ok_or_else(|| SummError::InvalidPath("the storage root has no parent".into()))?;
    let name = path.file_name().ok_or_else(|| SummError::InvalidPath(path.to_string()))?.to_string();
    Ok((parent, name))
}

struct TreeWriter {
    inner: Box<dyn Write + Send>,
}

impl Write for TreeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.inner.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl StorageWriter for TreeWriter {
    fn finish(mut self: Box<Self>) -> Result<()> {
        self.inner.flush()?;
        Ok(())
    }
}

impl<T: TreeOps> TreeStorage<T> {
    pub fn new(ops: T) -> Self {
        TreeStorage { ops }
    }

    fn require_absent(&self, path: &StoragePath) -> Result<()> {
        if self.ops.stat(path.as_str())?.is_some() {
            return Err(SummError::Conflict(format!("{path} already exists")));
        }
        Ok(())
    }

    /// Creates `name` in `parent` and checks the provider kept the name.
    fn create_exact(&self, parent: &StoragePath, name: &str, is_dir: bool) -> Result<()> {
        let got = self.ops.create(parent.as_str(), name, is_dir)?;
        if got != name {
            // The provider picked another name (conflict suffix or sanitizing): undo and fail.
            let made = if parent.is_root() { got.clone() } else { format!("{}/{}", parent, got) };
            let _ = self.ops.delete(&made);
            return Err(SummError::Storage(format!("the document provider created {got:?} instead of {name:?}")));
        }
        Ok(())
    }

    fn copy_tree(&self, from: &StoragePath, to: &StoragePath) -> Result<()> {
        let m = self.ops.stat(from.as_str())?.ok_or_else(|| SummError::NotFound(from.to_string()))?;
        let (tp, tn) = parent_and_name(to)?;
        if m.is_dir {
            self.create_exact(&tp, &tn, true)?;
            for child in self.ops.list(from.as_str())? {
                self.copy_tree(&from.join(&child.name)?, &to.join(&child.name)?)?;
            }
        } else {
            self.create_exact(&tp, &tn, false)?;
            let mut r = self.ops.reader(from.as_str())?;
            let mut w = self.ops.writer(to.as_str())?;
            std::io::copy(&mut r, &mut w)?;
            w.flush()?;
        }
        Ok(())
    }
}

impl<T: TreeOps> Storage for TreeStorage<T> {
    fn describe(&self) -> String {
        self.ops.describe()
    }

    fn check(&self) -> Result<StorageStatus> {
        let root = self.ops.stat("")?;
        if root.is_none() {
            return Ok(StorageStatus { readable: false, writable: false, free_bytes: None, message: "The granted folder is no longer accessible. Grant access again.".into() });
        }
        let probe = StoragePath::parse(".summ-write-test")?;
        if self.ops.stat(probe.as_str())?.is_some() {
            self.ops.delete(probe.as_str())?;
        }
        let writable = (|| -> Result<()> {
            self.create_exact(&StoragePath::root(), ".summ-write-test", false)?;
            let mut w = self.ops.writer(probe.as_str())?;
            w.write_all(b"ok")?;
            drop(w);
            let mut s = String::new();
            self.ops.reader(probe.as_str())?.read_to_string(&mut s)?;
            self.ops.delete(probe.as_str())?;
            if s != "ok" {
                return Err(SummError::Storage("read back different data".into()));
            }
            Ok(())
        })();
        Ok(match writable {
            Ok(()) => StorageStatus { readable: true, writable: true, free_bytes: self.ops.free_space(), message: "Read and write access confirmed.".into() },
            Err(e) => StorageStatus { readable: true, writable: false, free_bytes: None, message: format!("The folder can be read but not written: {e}") },
        })
    }

    fn metadata(&self, path: &StoragePath) -> Result<Option<EntryMeta>> {
        Ok(self.ops.stat(path.as_str())?.map(|e| meta(&e)))
    }

    fn list_dir(&self, path: &StoragePath) -> Result<Vec<DirEntry>> {
        match self.ops.stat(path.as_str())? {
            Some(e) if e.is_dir => {}
            Some(_) => return Err(SummError::Storage(format!("{path} is not a directory"))),
            None => return Err(SummError::NotFound(path.to_string())),
        }
        let mut v: Vec<DirEntry> = self.ops.list(path.as_str())?.iter().map(|e| DirEntry { name: e.name.clone(), meta: meta(e) }).collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(v)
    }

    fn create_dir_all(&self, path: &StoragePath) -> Result<()> {
        let mut cur = StoragePath::root();
        for c in path.components().map(str::to_string).collect::<Vec<_>>() {
            let next = cur.join(&c)?;
            match self.ops.stat(next.as_str())? {
                Some(e) if e.is_dir => {}
                Some(_) => return Err(SummError::Storage(format!("{next} exists and is not a directory"))),
                None => self.create_exact(&cur, &c, true)?,
            }
            cur = next;
        }
        Ok(())
    }

    fn open_read(&self, path: &StoragePath) -> Result<Box<dyn Read + Send>> {
        match self.ops.stat(path.as_str())? {
            Some(e) if !e.is_dir => self.ops.reader(path.as_str()),
            Some(_) => Err(SummError::Storage(format!("{path} is a directory"))),
            None => Err(SummError::NotFound(path.to_string())),
        }
    }

    fn open_write(&self, path: &StoragePath) -> Result<Box<dyn StorageWriter>> {
        let (parent, name) = parent_and_name(path)?;
        match self.ops.stat(path.as_str())? {
            Some(e) if e.is_dir => return Err(SummError::Storage(format!("{path} is a directory"))),
            Some(_) => {}
            None => {
                self.create_dir_all(&parent)?;
                self.create_exact(&parent, &name, false)?;
            }
        }
        Ok(Box::new(TreeWriter { inner: self.ops.writer(path.as_str())? }))
    }

    fn rename(&self, from: &StoragePath, to: &StoragePath) -> Result<()> {
        if from == to {
            return Ok(());
        }
        if self.ops.stat(from.as_str())?.is_none() {
            return Err(SummError::NotFound(from.to_string()));
        }
        self.require_absent(to)?;
        let (fp, fname) = parent_and_name(from)?;
        let (tp, tname) = parent_and_name(to)?;
        self.create_dir_all(&tp)?;
        if fp == tp {
            let got = self.ops.rename(from.as_str(), &tname)?;
            if got != tname {
                return Err(SummError::Storage(format!("the document provider renamed to {got:?} instead of {tname:?}")));
            }
            return Ok(());
        }
        // Different parent: try a native move when the name stays the same and the entry
        // is a file (Eden's provider cannot move directories).
        let is_dir = self.ops.stat(from.as_str())?.is_some_and(|e| e.is_dir);
        if fname == tname && !is_dir && self.ops.move_to(from.as_str(), tp.as_str())? {
            if self.ops.stat(to.as_str())?.is_some() && self.ops.stat(from.as_str())?.is_none() {
                return Ok(());
            }
            return Err(SummError::Storage(format!("moving {from} to {to} did not produce the expected result")));
        }
        // Fallback: copy, verify, then delete the source.
        if let Err(e) = self.copy_tree(from, to) {
            let _ = self.remove_dir_all_inner(to);
            return Err(e);
        }
        self.remove_dir_all_inner(from)
    }

    fn remove_file(&self, path: &StoragePath) -> Result<()> {
        match self.ops.stat(path.as_str())? {
            Some(e) if !e.is_dir => self.ops.delete(path.as_str()),
            Some(_) => Err(SummError::Storage(format!("{path} is a directory"))),
            None => Err(SummError::NotFound(path.to_string())),
        }
    }

    fn remove_dir(&self, path: &StoragePath) -> Result<()> {
        if path.is_root() {
            return Err(SummError::InvalidPath("refusing to remove the storage root".into()));
        }
        match self.ops.stat(path.as_str())? {
            Some(e) if e.is_dir => {
                if !self.ops.list(path.as_str())?.is_empty() {
                    return Err(SummError::Storage(format!("{path} is not empty")));
                }
                self.ops.delete(path.as_str())
            }
            Some(_) => Err(SummError::Storage(format!("{path} is not a directory"))),
            None => Err(SummError::NotFound(path.to_string())),
        }
    }

    fn remove_dir_all(&self, path: &StoragePath) -> Result<()> {
        if path.is_root() {
            return Err(SummError::InvalidPath("refusing to remove the storage root".into()));
        }
        self.remove_dir_all_inner(path)
    }

    fn free_space(&self) -> Option<u64> {
        self.ops.free_space()
    }
}

impl<T: TreeOps> TreeStorage<T> {
    fn remove_dir_all_inner(&self, path: &StoragePath) -> Result<()> {
        let Some(e) = self.ops.stat(path.as_str())? else { return Ok(()) };
        if e.is_dir {
            for child in self.ops.list(path.as_str())? {
                self.remove_dir_all_inner(&path.join(&child.name)?)?;
            }
        }
        self.ops.delete(path.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;
    use std::collections::BTreeMap;

    /// Mimics Eden's DocumentProvider: conflict-suffixing create, overwriting rename,
    /// non-recursive delete, file-only move (done as copy + delete).
    #[derive(Default)]
    struct FakeEden {
        // path -> None for dir, Some(bytes) for file
        nodes: Arc<Mutex<BTreeMap<String, Option<Vec<u8>>>>>,
        life: Life,
    }

    /// Changes left until the app is "killed": the last one is cut short if it writes data,
    /// and everything after it fails. `None` never dies.
    #[derive(Default, Clone)]
    struct Life(Arc<Mutex<Option<usize>>>);

    impl Life {
        fn set(&self, changes: Option<usize>) {
            *self.0.lock() = changes;
        }
        fn alive(&self) -> Result<()> {
            if *self.0.lock() == Some(0) { Err(SummError::Storage("killed".into())) } else { Ok(()) }
        }
        fn change(&self) -> Result<()> {
            self.alive()?;
            if let Some(n) = self.0.lock().as_mut() {
                *n -= 1;
            }
            Ok(())
        }
        /// Stores file contents, only half of them when this is the last change.
        fn write(&self, nodes: &mut BTreeMap<String, Option<Vec<u8>>>, path: String, data: &[u8]) -> Result<()> {
            self.change()?;
            let dying = self.alive();
            let len = if dying.is_err() { data.len() / 2 } else { data.len() };
            nodes.insert(path, Some(data[..len].to_vec()));
            dying
        }
    }

    fn join(p: &str, n: &str) -> String {
        if p.is_empty() { n.to_string() } else { format!("{p}/{n}") }
    }
    fn parent(p: &str) -> &str {
        p.rsplit_once('/').map(|(a, _)| a).unwrap_or("")
    }

    struct W {
        nodes: Arc<Mutex<BTreeMap<String, Option<Vec<u8>>>>>,
        life: Life,
        path: String,
        buf: Vec<u8>,
        dirty: bool,
    }
    impl Write for W {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.buf.extend_from_slice(b);
            self.dirty = true;
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            if std::mem::take(&mut self.dirty) {
                self.life.write(&mut self.nodes.lock(), self.path.clone(), &self.buf).map_err(std::io::Error::other)?;
            }
            Ok(())
        }
    }
    impl Drop for W {
        fn drop(&mut self) {
            let _ = self.flush();
        }
    }

    impl TreeOps for FakeEden {
        fn describe(&self) -> String {
            "fake".into()
        }
        fn stat(&self, path: &str) -> Result<Option<SafEntry>> {
            self.life.alive()?;
            if path.is_empty() {
                return Ok(Some(SafEntry { name: "root".into(), is_dir: true, size: 0, modified_ms: None }));
            }
            Ok(self.nodes.lock().get(path).map(|n| SafEntry {
                name: path.rsplit('/').next().unwrap().into(),
                is_dir: n.is_none(),
                size: n.as_ref().map(|b| b.len() as u64).unwrap_or(0),
                modified_ms: None,
            }))
        }
        fn list(&self, path: &str) -> Result<Vec<SafEntry>> {
            self.life.alive()?;
            let keys: Vec<String> = self.nodes.lock().keys().filter(|k| parent(k) == path && k.as_str() != path).cloned().collect();
            Ok(keys.iter().map(|k| self.stat(k).unwrap().unwrap()).collect())
        }
        fn create(&self, p: &str, name: &str, is_dir: bool) -> Result<String> {
            self.life.change()?;
            let mut n = self.nodes.lock();
            let mut chosen = name.to_string();
            let mut i = 1;
            while n.contains_key(&join(p, &chosen)) {
                let (base, ext) = name.rsplit_once('.').unwrap_or((name, name));
                chosen = format!("{base} ({i}).{ext}");
                i += 1;
            }
            n.insert(join(p, &chosen), if is_dir { None } else { Some(vec![]) });
            Ok(chosen)
        }
        fn reader(&self, path: &str) -> Result<Box<dyn Read + Send>> {
            let b = self.nodes.lock().get(path).cloned().flatten().ok_or_else(|| SummError::NotFound(path.into()))?;
            Ok(Box::new(std::io::Cursor::new(b)))
        }
        fn writer(&self, path: &str) -> Result<Box<dyn Write + Send>> {
            self.life.alive()?;
            // "wt" truncates right away.
            self.nodes.lock().insert(path.into(), Some(vec![]));
            Ok(Box::new(W { nodes: self.nodes.clone(), life: self.life.clone(), path: path.into(), buf: vec![], dirty: false }))
        }
        fn rename(&self, path: &str, new_name: &str) -> Result<String> {
            self.life.change()?;
            let mut n = self.nodes.lock();
            let to = join(parent(path), new_name);
            let moved: Vec<(String, Option<Vec<u8>>)> = n.iter().filter(|(k, _)| k.as_str() == path || k.starts_with(&format!("{path}/"))).map(|(k, v)| (k.clone(), v.clone())).collect();
            for (k, v) in moved {
                n.remove(&k);
                n.insert(format!("{to}{}", &k[path.len()..]), v);
            }
            Ok(new_name.into())
        }
        fn move_to(&self, path: &str, new_parent: &str) -> Result<bool> {
            let mut n = self.nodes.lock();
            match n.get(path).cloned() {
                Some(Some(b)) => {
                    self.life.write(&mut n, join(new_parent, path.rsplit('/').next().unwrap()), &b)?;
                    self.life.change()?;
                    n.remove(path);
                    Ok(true)
                }
                _ => Err(SummError::Storage("Couldn't move document".into())),
            }
        }
        fn delete(&self, path: &str) -> Result<()> {
            let mut n = self.nodes.lock();
            if n.keys().any(|k| k.starts_with(&format!("{path}/"))) {
                return Err(SummError::Storage("Couldn't delete document".into()));
            }
            self.life.change()?;
            n.remove(path).map(|_| ()).ok_or_else(|| SummError::NotFound(path.into()))
        }
        fn free_space(&self) -> Option<u64> {
            Some(1 << 30)
        }
    }

    fn sp(s: &str) -> StoragePath {
        StoragePath::parse(s).unwrap()
    }

    fn write(s: &dyn Storage, p: &str, data: &[u8]) {
        let mut w = s.open_write(&sp(p)).unwrap();
        w.write_all(data).unwrap();
        w.finish().unwrap();
    }

    fn read(s: &dyn Storage, p: &str) -> Vec<u8> {
        let mut v = vec![];
        s.open_read(&sp(p)).unwrap().read_to_end(&mut v).unwrap();
        v
    }

    #[test]
    fn storage_contract_over_eden_like_provider() {
        let s = TreeStorage::new(FakeEden::default());
        assert!(s.check().unwrap().writable);
        write(&s, "ultimate/mods/A/fighter/x.bin", b"one");
        // open_write on an existing file truncates instead of creating "x (1).bin".
        write(&s, "ultimate/mods/A/fighter/x.bin", b"two");
        assert_eq!(read(&s, "ultimate/mods/A/fighter/x.bin"), b"two");
        assert_eq!(s.list_dir(&sp("ultimate/mods/A/fighter")).unwrap().len(), 1);

        // rename refuses an existing destination (the provider would overwrite).
        write(&s, "ultimate/mods/B.txt", b"b");
        write(&s, "ultimate/mods/C.txt", b"c");
        assert!(s.rename(&sp("ultimate/mods/B.txt"), &sp("ultimate/mods/C.txt")).is_err());
        assert_eq!(read(&s, "ultimate/mods/C.txt"), b"c");

        // Directory move to another parent falls back to copy + delete.
        s.rename(&sp("ultimate/mods/A"), &sp(".summ/disabled/m1/ultimate/mods/A")).unwrap();
        assert!(s.metadata(&sp("ultimate/mods/A")).unwrap().is_none());
        assert_eq!(read(&s, ".summ/disabled/m1/ultimate/mods/A/fighter/x.bin"), b"two");

        // File move uses the provider's move.
        s.rename(&sp("ultimate/mods/B.txt"), &sp(".summ/B.txt")).unwrap();
        assert_eq!(read(&s, ".summ/B.txt"), b"b");

        // remove_dir only removes empty dirs; remove_dir_all works bottom-up.
        assert!(s.remove_dir(&sp(".summ")).is_err());
        s.remove_dir_all(&sp(".summ")).unwrap();
        assert!(s.metadata(&sp(".summ")).unwrap().is_none());
        assert!(s.remove_dir_all(&StoragePath::root()).is_err());
    }

    use summ_database::Database;
    use summ_emulators::ModLayout;
    use summ_installer::{InstallContext, InstallRequest, SourceTree, execute_install, library, plan_install, recover};

    struct Source(&'static [(&'static str, &'static str)]);
    impl SourceTree for Source {
        fn open(&self, path: &StoragePath) -> Result<Box<dyn Read + Send>> {
            let (_, data) = self.0.iter().find(|(p, _)| *p == path.as_str()).ok_or_else(|| SummError::NotFound(path.to_string()))?;
            Ok(Box::new(data.as_bytes()))
        }
    }

    fn install(ctx: InstallContext<'_>, src: &Source, name: &str, existing: Option<&str>) -> Result<String> {
        let files: Vec<_> = src.0.iter().map(|(p, d)| (sp(p), d.len() as u64)).collect();
        let mut req = InstallRequest::local(name);
        req.existing_mod_id = existing.map(str::to_string);
        let plan = plan_install(ctx, &files, req)?;
        Ok(execute_install(ctx, &plan, src, true, None)?.mod_id)
    }

    const V1: Source = Source(&[("M/fighter/a.bin", "first a"), ("M/fighter/deep/b.bin", "first b"), ("libshared.nro", "shared from M")]);
    const V2: Source = Source(&[("M/fighter/a.bin", "second a"), ("M/fighter/c.bin", "second c"), ("libshared.nro", "new shared from M")]);
    const OTHER: Source = Source(&[("libshared.nro", "shared from other"), ("libmanual.nro", "manual from other")]);

    /// What the user cares about: live files, and the contents of files SUMM set aside.
    type Outcome = (BTreeMap<String, Vec<u8>>, Vec<Vec<u8>>);

    fn outcome(s: &TreeStorage<FakeEden>) -> Outcome {
        let mut live = BTreeMap::new();
        let mut kept = Vec::new();
        for (path, data) in s.ops.nodes.lock().iter() {
            let Some(data) = data else { continue };
            if path.starts_with(".summ/") { kept.push(data.clone()) } else { live.insert(path.clone(), data.clone()); }
        }
        kept.sort();
        (live, kept)
    }

    /// Kills the app at every change an operation makes, and again at changes of the recovery
    /// that follows. The files must end up exactly as before or after the operation.
    fn kill_everywhere(name: &str, enabled: bool, op: fn(InstallContext<'_>, &str) -> Result<()>) {
        const FOREVER: usize = 1 << 30;
        let layout = ModLayout::standard();
        // Runs the operation, dying after `first` changes, and recovery, dying after
        // `second`; then recovers undisturbed. Returns the changes each used.
        let run = |first: usize, second: usize, expected: Option<&Outcome>| -> (usize, usize, Outcome) {
            let s = TreeStorage::new(FakeEden::default());
            let db = Database::open_in_memory().unwrap();
            let ctx = InstallContext { storage: &s, db: &db, emulator_id: "e", layout: &layout };
            write(&s, "atmosphere/contents/01006A800016E000/romfs/skyline/plugins/libmanual.nro", b"installed by hand");
            let id = install(ctx, &V1, "M", None).unwrap();
            if !enabled {
                library::set_enabled(ctx, &id, false).unwrap();
            }
            let before = outcome(&s);
            let life = s.ops.life.clone();
            let used = |budget: usize| budget - life.0.lock().unwrap();

            life.set(Some(first));
            let done = op(ctx, &id).is_ok();
            let used_first = used(first);
            life.set(Some(second));
            let _ = recover(ctx);
            let used_second = used(second);
            life.set(None);
            recover(ctx).unwrap();

            let after = outcome(&s);
            let at = format!("{name}: killed after {first} changes, then {second}");
            assert!(db.open_transactions().unwrap().is_empty(), "{at}");
            assert!(!s.ops.nodes.lock().keys().any(|k| k.starts_with(".summ/backups/")), "{at}");
            match expected {
                Some(e) if done => assert_eq!(&after, e, "{at}"),
                Some(_) => assert_eq!(after, before, "{at}"),
                None => assert!(done, "{at}"),
            }
            (used_first, used_second, after)
        };
        let (changes, _, expected) = run(FOREVER, FOREVER, None);
        assert!(changes > 5, "{name}: {changes}");
        for first in 0..changes {
            let (_, recovery, _) = run(first, FOREVER, Some(&expected));
            for second in 0..recovery {
                run(first, second, Some(&expected));
            }
        }
    }

    #[test]
    fn killed_while_updating() {
        kill_everywhere("update", true, |ctx, id| install(ctx, &V2, "M", Some(id)).map(|_| ()));
    }

    #[test]
    fn killed_while_updating_a_disabled_mod() {
        kill_everywhere("update disabled", false, |ctx, id| install(ctx, &V2, "M", Some(id)).map(|_| ()));
    }

    #[test]
    fn killed_while_overwriting_other_files() {
        kill_everywhere("overwrite", true, |ctx, _| install(ctx, &OTHER, "Other", None).map(|_| ()));
    }

    #[test]
    fn killed_while_disabling() {
        kill_everywhere("disable", true, |ctx, id| library::set_enabled(ctx, id, false).map(|_| ()));
    }

    #[test]
    fn killed_while_enabling() {
        kill_everywhere("enable", false, |ctx, id| library::set_enabled(ctx, id, true).map(|_| ()));
    }

    #[test]
    fn killed_while_uninstalling() {
        kill_everywhere("uninstall", true, |ctx, id| library::uninstall(ctx, id).map(|_| ()));
    }

    #[test]
    fn self_test_passes_on_eden_like_provider() {
        let lines = self_test(Arc::new(TreeStorage::new(FakeEden::default())));
        assert!(lines.iter().all(|l| l.starts_with("OK")), "{lines:#?}");
    }

    struct Factory(Arc<TreeStorage<FakeEden>>);
    impl summ_engine::StorageFactory for Factory {
        fn open_tree(&self, _uri: &str) -> Result<summ_storage::SharedStorage> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn engine_lifecycle_over_document_tree() {
        let tree = Arc::new(TreeStorage::new(FakeEden::default()));
        tree.create_dir_all(&sp("sdmc")).unwrap();
        let tmp = std::env::temp_dir().join(format!("summ-ffi-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let paths = summ_engine::AppPaths::from_roots(tmp.join("data"), tmp.join("cache"));
        let engine = summ_engine::Engine::new(summ_engine::EngineConfig { paths, os: summ_core::OsKind::Android }, Some(Arc::new(Factory(tree.clone())))).unwrap();
        let install = engine.emulator_from_android_tree("eden", "dev.eden.eden_emulator", "content://dev.eden.eden_emulator.user/tree/root", Some("0.0.4".into())).unwrap();
        let state = engine.set_active_emulator(install).unwrap();
        assert!(state.storage_ok, "{state:?}");
        engine.set_game_version(Some("13.0.3".into())).unwrap();

        // A loose mod folder as a local source.
        let src = tmp.join("Cool Mario");
        std::fs::create_dir_all(src.join("fighter/mario/model/body/c00")).unwrap();
        std::fs::write(src.join("fighter/mario/model/body/c00/model.numatb"), b"m").unwrap();
        let plan = engine.plan_local(src.to_str().unwrap(), None).unwrap();
        let (view, _) = engine.execute_plan(&plan.plan_id, false).unwrap();
        let f = "sdmc/ultimate/mods/Cool Mario/fighter/mario/model/body/c00/model.numatb";
        assert_eq!(read(tree.as_ref(), f), b"m");

        // Disable moves the folder (copy fallback on this provider), enable moves it back.
        engine.set_mod_enabled(&view.id, false).unwrap();
        assert!(tree.metadata(&sp("sdmc/ultimate/mods/Cool Mario")).unwrap().is_none());
        engine.set_mod_enabled(&view.id, true).unwrap();
        assert_eq!(read(tree.as_ref(), f), b"m");

        engine.uninstall_mod(&view.id).unwrap();
        assert!(tree.metadata(&sp(f)).unwrap().is_none());
        assert!(engine.mods().unwrap().is_empty());
        drop(engine);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

/// Storage proof of concept: exercises every operation SUMM needs inside `.summ-selftest`
/// and removes it again. Never touches anything else in the tree.
pub fn self_test(s: Arc<dyn Storage>) -> Vec<String> {
    let mut out = Vec::new();
    let mut step = |name: &str, r: Result<String>| match r {
        Ok(detail) => out.push(format!("OK    {name}{}", if detail.is_empty() { String::new() } else { format!(": {detail}") })),
        Err(e) => out.push(format!("FAIL  {name}: {e}")),
    };
    let base = StoragePath::parse(".summ-selftest").expect("static path");
    let p = |rel: &str| base.join(rel).expect("static path");
    step("check access", s.check().map(|st| format!("readable={} writable={} free={:?} — {}", st.readable, st.writable, st.free_bytes, st.message)));
    step("remove leftovers", s.remove_dir_all(&base).map(|_| String::new()).or_else(|e| if matches!(e, SummError::NotFound(_)) { Ok(String::new()) } else { Err(e) }));
    step("create nested folders", s.create_dir_all(&p("a/b/c")).map(|_| String::new()));
    let data: Vec<u8> = (0..(3 * 1024 * 1024 + 17)).map(|i| (i % 251) as u8).collect();
    step("write 3 MiB file", (|| {
        let mut w = s.open_write(&p("a/b/c/data.bin"))?;
        w.write_all(&data)?;
        w.finish()?;
        Ok(String::new())
    })());
    step("read back and compare", (|| {
        let mut v = Vec::new();
        s.open_read(&p("a/b/c/data.bin"))?.read_to_end(&mut v)?;
        if v != data {
            return Err(SummError::Integrity(format!("read {} bytes, expected {}", v.len(), data.len())));
        }
        Ok(format!("{} bytes match", v.len()))
    })());
    step("overwrite truncates", (|| {
        let mut w = s.open_write(&p("a/b/c/data.bin"))?;
        w.write_all(b"short")?;
        w.finish()?;
        let size = s.metadata(&p("a/b/c/data.bin"))?.map(|m| m.size).unwrap_or(0);
        if size != 5 {
            return Err(SummError::Integrity(format!("size after overwrite is {size}")));
        }
        Ok(String::new())
    })());
    step("rename in place", s.rename(&p("a/b/c/data.bin"), &p("a/b/c/renamed.bin")).map(|_| String::new()));
    step("move file to another folder", s.rename(&p("a/b/c/renamed.bin"), &p("moved/renamed.bin")).map(|_| String::new()));
    step("move folder to another folder", s.rename(&p("a/b"), &p("moved/b")).map(|_| String::new()));
    step("list folder", s.list_dir(&p("moved")).map(|v| v.iter().map(|e| e.name.clone()).collect::<Vec<_>>().join(", ")));
    step("refuse rename onto existing file", (|| {
        let mut w = s.open_write(&p("moved/other.bin"))?;
        w.write_all(b"x")?;
        w.finish()?;
        match s.rename(&p("moved/other.bin"), &p("moved/renamed.bin")) {
            Err(_) => Ok(String::new()),
            Ok(()) => Err(SummError::Storage("an existing file was overwritten".into())),
        }
    })());
    step("delete everything", s.remove_dir_all(&base).map(|_| String::new()));
    step("verify cleanup", s.metadata(&base).map(|m| if m.is_none() { String::new() } else { "folder still present".into() }));
    out
}
