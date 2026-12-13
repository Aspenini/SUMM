use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::sync::Arc;

use parking_lot::Mutex;
use summ_core::{Result, StoragePath, SummError};

use crate::{DirEntry, EntryKind, EntryMeta, Storage, StorageStatus, StorageWriter};

#[derive(Clone, Debug)]
enum Node {
    Dir,
    File(Arc<Vec<u8>>),
}

/// In-memory storage. Used for dry runs, previews and tests.
#[derive(Default, Clone)]
pub struct MemoryStorage {
    nodes: Arc<Mutex<BTreeMap<String, Node>>>,
    read_only: bool,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    fn ensure_writable(&self) -> Result<()> {
        if self.read_only {
            Err(SummError::Storage("storage is read-only".into()))
        } else {
            Ok(())
        }
    }

    fn mkdirs(nodes: &mut BTreeMap<String, Node>, path: &StoragePath) -> Result<()> {
        let mut cur = StoragePath::root();
        for c in path.components() {
            cur = cur.join(c)?;
            match nodes.get(cur.as_str()) {
                Some(Node::File(_)) => {
                    return Err(SummError::Storage(format!("{cur} is a file")));
                }
                Some(Node::Dir) => {}
                None => {
                    nodes.insert(cur.as_str().to_string(), Node::Dir);
                }
            }
        }
        Ok(())
    }

    /// Snapshot of all files, for assertions.
    pub fn files(&self) -> BTreeMap<String, Vec<u8>> {
        self.nodes
            .lock()
            .iter()
            .filter_map(|(k, v)| match v {
                Node::File(d) => Some((k.clone(), d.as_ref().clone())),
                Node::Dir => None,
            })
            .collect()
    }
}

struct MemWriter {
    storage: MemoryStorage,
    path: StoragePath,
    buf: Vec<u8>,
}

impl Write for MemWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl StorageWriter for MemWriter {
    fn finish(self: Box<Self>) -> Result<()> {
        let mut nodes = self.storage.nodes.lock();
        nodes.insert(self.path.as_str().to_string(), Node::File(Arc::new(self.buf)));
        Ok(())
    }
}

fn child_prefix(path: &StoragePath) -> String {
    if path.is_root() { String::new() } else { format!("{}/", path.as_str()) }
}

impl Storage for MemoryStorage {
    fn describe(&self) -> String {
        "memory".into()
    }

    fn check(&self) -> Result<StorageStatus> {
        Ok(StorageStatus {
            readable: true,
            writable: !self.read_only,
            free_bytes: None,
            message: "in-memory storage".into(),
        })
    }

    fn metadata(&self, path: &StoragePath) -> Result<Option<EntryMeta>> {
        if path.is_root() {
            return Ok(Some(EntryMeta { kind: EntryKind::Dir, size: 0, modified: None }));
        }
        Ok(self.nodes.lock().get(path.as_str()).map(|n| match n {
            Node::Dir => EntryMeta { kind: EntryKind::Dir, size: 0, modified: None },
            Node::File(d) => EntryMeta { kind: EntryKind::File, size: d.len() as u64, modified: None },
        }))
    }

    fn list_dir(&self, path: &StoragePath) -> Result<Vec<DirEntry>> {
        let nodes = self.nodes.lock();
        if !path.is_root() && !matches!(nodes.get(path.as_str()), Some(Node::Dir)) {
            return Err(SummError::NotFound(format!("directory {path}")));
        }
        let prefix = child_prefix(path);
        let mut out = Vec::new();
        for (k, v) in nodes.range(prefix.clone()..) {
            let Some(rest) = k.strip_prefix(&prefix) else { break };
            if rest.is_empty() || rest.contains('/') {
                continue;
            }
            out.push(DirEntry {
                name: rest.to_string(),
                meta: match v {
                    Node::Dir => EntryMeta { kind: EntryKind::Dir, size: 0, modified: None },
                    Node::File(d) => EntryMeta { kind: EntryKind::File, size: d.len() as u64, modified: None },
                },
            });
        }
        Ok(out)
    }

    fn create_dir_all(&self, path: &StoragePath) -> Result<()> {
        self.ensure_writable()?;
        Self::mkdirs(&mut self.nodes.lock(), path)
    }

    fn open_read(&self, path: &StoragePath) -> Result<Box<dyn Read + Send>> {
        match self.nodes.lock().get(path.as_str()) {
            Some(Node::File(d)) => Ok(Box::new(Cursor::new(d.as_ref().clone()))),
            Some(Node::Dir) => Err(SummError::Storage(format!("{path} is a directory"))),
            None => Err(SummError::NotFound(path.to_string())),
        }
    }

    fn open_write(&self, path: &StoragePath) -> Result<Box<dyn StorageWriter>> {
        self.ensure_writable()?;
        {
            let mut nodes = self.nodes.lock();
            if let Some(parent) = path.parent() {
                Self::mkdirs(&mut nodes, &parent)?;
            }
            if matches!(nodes.get(path.as_str()), Some(Node::Dir)) {
                return Err(SummError::Storage(format!("{path} is a directory")));
            }
        }
        Ok(Box::new(MemWriter { storage: self.clone(), path: path.clone(), buf: Vec::new() }))
    }

    fn rename(&self, from: &StoragePath, to: &StoragePath) -> Result<()> {
        self.ensure_writable()?;
        let mut nodes = self.nodes.lock();
        if nodes.contains_key(to.as_str()) {
            return Err(SummError::Storage(format!("rename destination {to} already exists")));
        }
        let Some(node) = nodes.remove(from.as_str()) else {
            return Err(SummError::NotFound(from.to_string()));
        };
        if let Some(parent) = to.parent() {
            Self::mkdirs(&mut nodes, &parent)?;
        }
        let is_dir = matches!(node, Node::Dir);
        nodes.insert(to.as_str().to_string(), node);
        if is_dir {
            let old_prefix = child_prefix(from);
            let moved: Vec<(String, Node)> = nodes
                .range(old_prefix.clone()..)
                .take_while(|(k, _)| k.starts_with(&old_prefix))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            for (k, v) in moved {
                nodes.remove(&k);
                let rest = &k[old_prefix.len()..];
                nodes.insert(format!("{}/{}", to.as_str(), rest), v);
            }
        }
        Ok(())
    }

    fn remove_file(&self, path: &StoragePath) -> Result<()> {
        self.ensure_writable()?;
        let mut nodes = self.nodes.lock();
        match nodes.get(path.as_str()) {
            Some(Node::File(_)) => {
                nodes.remove(path.as_str());
                Ok(())
            }
            Some(Node::Dir) => Err(SummError::Storage(format!("{path} is a directory"))),
            None => Err(SummError::NotFound(path.to_string())),
        }
    }

    fn remove_dir(&self, path: &StoragePath) -> Result<()> {
        self.ensure_writable()?;
        if path.is_root() {
            return Err(SummError::Storage("refusing to remove the storage root".into()));
        }
        let mut nodes = self.nodes.lock();
        let prefix = child_prefix(path);
        if nodes.range(prefix.clone()..).next().is_some_and(|(k, _)| k.starts_with(&prefix)) {
            return Err(SummError::Storage(format!("directory {path} is not empty")));
        }
        match nodes.remove(path.as_str()) {
            Some(Node::Dir) => Ok(()),
            Some(other) => {
                nodes.insert(path.as_str().to_string(), other);
                Err(SummError::Storage(format!("{path} is not a directory")))
            }
            None => Err(SummError::NotFound(path.to_string())),
        }
    }

    fn remove_dir_all(&self, path: &StoragePath) -> Result<()> {
        self.ensure_writable()?;
        if path.is_root() {
            return Err(SummError::Storage("refusing to remove the storage root".into()));
        }
        let mut nodes = self.nodes.lock();
        let prefix = child_prefix(path);
        let keys: Vec<String> = nodes
            .range(prefix.clone()..)
            .take_while(|(k, _)| k.starts_with(&prefix))
            .map(|(k, _)| k.clone())
            .collect();
        for k in keys {
            nodes.remove(&k);
        }
        nodes.remove(path.as_str());
        Ok(())
    }

    fn free_space(&self) -> Option<u64> {
        None
    }
}
