use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use summ_core::{Result, StoragePath, SummError};

use crate::{DirEntry, EntryKind, EntryMeta, Storage, StorageStatus, StorageWriter};

/// Native filesystem storage rooted at a directory.
#[derive(Clone, Debug)]
pub struct LocalStorage {
    root: PathBuf,
}

impl LocalStorage {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        LocalStorage { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves `path` under the root, refusing to traverse symbolic links so a planted
    /// link can never redirect writes outside the storage root.
    fn resolve(&self, path: &StoragePath) -> Result<PathBuf> {
        let comps: Vec<&str> = path.components().collect();
        let mut cur = self.root.clone();
        for (i, comp) in comps.iter().enumerate() {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(SummError::Storage(format!(
                        "refusing to follow symbolic link at {}",
                        cur.display()
                    )));
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // The rest of the path does not exist yet, so it cannot contain links.
                    for rest in &comps[i + 1..] {
                        cur.push(rest);
                    }
                    return Ok(cur);
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(cur)
    }

    fn meta_of(m: &fs::Metadata) -> EntryMeta {
        let modified = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        EntryMeta {
            kind: if m.is_dir() { EntryKind::Dir } else { EntryKind::File },
            size: if m.is_dir() { 0 } else { m.len() },
            modified,
        }
    }
}

struct LocalWriter {
    inner: BufWriter<File>,
}

impl Write for LocalWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.inner.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl StorageWriter for LocalWriter {
    fn finish(mut self: Box<Self>) -> Result<()> {
        self.inner.flush()?;
        self.inner.get_ref().sync_all()?;
        Ok(())
    }
}

impl Storage for LocalStorage {
    fn describe(&self) -> String {
        format!("local:{}", self.root.display())
    }

    fn check(&self) -> Result<StorageStatus> {
        if !self.root.is_dir() {
            return Ok(StorageStatus {
                readable: false,
                writable: false,
                free_bytes: None,
                message: format!("{} does not exist or is not a directory", self.root.display()),
            });
        }
        let readable = fs::read_dir(&self.root).is_ok();
        let probe = self.root.join(format!(".summ-write-probe-{}", std::process::id()));
        let writable = File::create(&probe).and_then(|mut f| f.write_all(b"ok")).is_ok();
        let _ = fs::remove_file(&probe);
        Ok(StorageStatus {
            readable,
            writable,
            free_bytes: self.free_space(),
            message: if readable && writable {
                "readable and writable".into()
            } else if readable {
                "read-only".into()
            } else {
                "not readable".into()
            },
        })
    }

    fn metadata(&self, path: &StoragePath) -> Result<Option<EntryMeta>> {
        let p = self.resolve(path)?;
        match fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => Ok(None),
            Ok(m) => Ok(Some(Self::meta_of(&m))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn list_dir(&self, path: &StoragePath) -> Result<Vec<DirEntry>> {
        let p = self.resolve(path)?;
        let mut out = Vec::new();
        for entry in fs::read_dir(&p)? {
            let entry = entry?;
            let ft = entry.file_type()?;
            if ft.is_symlink() {
                tracing::debug!("skipping symbolic link {}", entry.path().display());
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                tracing::warn!("skipping non UTF-8 file name in {}", p.display());
                continue;
            };
            let m = entry.metadata()?;
            out.push(DirEntry { name, meta: Self::meta_of(&m) });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    fn create_dir_all(&self, path: &StoragePath) -> Result<()> {
        let p = self.resolve(path)?;
        fs::create_dir_all(p)?;
        Ok(())
    }

    fn open_read(&self, path: &StoragePath) -> Result<Box<dyn Read + Send>> {
        let p = self.resolve(path)?;
        Ok(Box::new(std::io::BufReader::with_capacity(256 * 1024, File::open(p)?)))
    }

    fn open_write(&self, path: &StoragePath) -> Result<Box<dyn StorageWriter>> {
        let p = self.resolve(path)?;
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        let f = File::create(&p)?;
        Ok(Box::new(LocalWriter { inner: BufWriter::with_capacity(256 * 1024, f) }))
    }

    fn rename(&self, from: &StoragePath, to: &StoragePath) -> Result<()> {
        let a = self.resolve(from)?;
        let b = self.resolve(to)?;
        if fs::symlink_metadata(&b).is_ok() {
            return Err(SummError::Storage(format!("rename destination {to} already exists")));
        }
        if let Some(parent) = b.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::rename(a, b)?;
        Ok(())
    }

    fn remove_file(&self, path: &StoragePath) -> Result<()> {
        let p = self.resolve(path)?;
        fs::remove_file(p)?;
        Ok(())
    }

    fn remove_dir(&self, path: &StoragePath) -> Result<()> {
        if path.is_root() {
            return Err(SummError::Storage("refusing to remove the storage root".into()));
        }
        let p = self.resolve(path)?;
        fs::remove_dir(p)?;
        Ok(())
    }

    fn remove_dir_all(&self, path: &StoragePath) -> Result<()> {
        if path.is_root() {
            return Err(SummError::Storage("refusing to remove the storage root".into()));
        }
        let p = self.resolve(path)?;
        // `remove_dir_all` does not follow symlinks (it removes the link itself).
        fs::remove_dir_all(p)?;
        Ok(())
    }

    fn free_space(&self) -> Option<u64> {
        fs4::available_space(&self.root).ok()
    }
}
