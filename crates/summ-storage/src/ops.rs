//! Higher level operations built on top of [`Storage`].

use std::io::{BufRead, Read, Write};

use sha2::{Digest, Sha256};
use summ_core::{Result, StoragePath, SummError};

use crate::{EntryMeta, Storage};

const CHUNK: usize = 256 * 1024;

pub fn exists(s: &dyn Storage, p: &StoragePath) -> Result<bool> {
    Ok(s.metadata(p)?.is_some())
}

pub fn is_dir(s: &dyn Storage, p: &StoragePath) -> Result<bool> {
    Ok(s.metadata(p)?.is_some_and(|m| m.is_dir()))
}

pub fn is_file(s: &dyn Storage, p: &StoragePath) -> Result<bool> {
    Ok(s.metadata(p)?.is_some_and(|m| m.is_file()))
}

/// Reads a whole file, refusing files larger than `limit` bytes.
pub fn read_to_vec(s: &dyn Storage, p: &StoragePath, limit: u64) -> Result<Vec<u8>> {
    let mut r = s.open_read(p)?.take(limit + 1);
    let mut out = Vec::new();
    r.read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(SummError::Storage(format!("{p} exceeds the {limit} byte read limit")));
    }
    Ok(out)
}

pub fn read_to_string(s: &dyn Storage, p: &StoragePath, limit: u64) -> Result<String> {
    String::from_utf8(read_to_vec(s, p, limit)?)
        .map_err(|_| SummError::Storage(format!("{p} is not valid UTF-8")))
}

pub fn write_bytes(s: &dyn Storage, p: &StoragePath, data: &[u8]) -> Result<()> {
    let mut w = s.open_write(p)?;
    w.write_all(data)?;
    w.finish()
}

/// Progress callback: `(bytes_done)`. Returning `false` cancels the copy.
pub type CopyProgress<'a> = &'a mut dyn FnMut(u64) -> bool;

/// Streams `reader` into `dest`, returning `(bytes, sha256 hex)`.
pub fn write_stream(
    s: &dyn Storage,
    dest: &StoragePath,
    reader: &mut dyn Read,
    mut progress: Option<CopyProgress<'_>>,
) -> Result<(u64, String)> {
    let mut w = s.open_write(dest)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0u64;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        w.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        total += n as u64;
        if let Some(cb) = progress.as_mut() {
            if !cb(total) {
                drop(w);
                let _ = s.remove_file(dest);
                return Err(SummError::Cancelled);
            }
        }
    }
    w.finish()?;
    Ok((total, hex::encode(hasher.finalize())))
}

/// Writes `data` so readers never observe a partially written file: the content goes to a
/// temporary sibling first, which then replaces the destination.
pub fn write_atomic(s: &dyn Storage, p: &StoragePath, data: &[u8]) -> Result<()> {
    let tmp = sibling(p, ".summ-tmp")?;
    if exists(s, &tmp)? {
        s.remove_file(&tmp)?;
    }
    write_bytes(s, &tmp, data)?;
    replace(s, &tmp, p)
}

/// Moves `from` over `to`, replacing `to` if it exists. The previous destination is kept
/// under a `.summ-old` name until the move succeeded, so a failure leaves it in place.
pub fn replace(s: &dyn Storage, from: &StoragePath, to: &StoragePath) -> Result<()> {
    if exists(s, to)? {
        let old = sibling(to, ".summ-old")?;
        if exists(s, &old)? {
            s.remove_file(&old)?;
        }
        s.rename(to, &old)?;
        if let Err(e) = s.rename(from, to) {
            let _ = s.rename(&old, to);
            return Err(e);
        }
        s.remove_file(&old)?;
        Ok(())
    } else {
        s.rename(from, to)
    }
}

/// `name` + `suffix` in the same directory.
pub fn sibling(p: &StoragePath, suffix: &str) -> Result<StoragePath> {
    let name = p
        .file_name()
        .ok_or_else(|| SummError::InvalidPath("cannot derive a sibling of the root".into()))?;
    let parent = p.parent().unwrap_or_default();
    parent.join(&format!("{name}{suffix}"))
}

pub fn sha256(s: &dyn Storage, p: &StoragePath) -> Result<String> {
    let mut r = s.open_read(p)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        };
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Whether `a` holds nothing that `b` does not: a file whose content is the beginning of `b`
/// (or all of it), or a directory of such files. True for what an interrupted copy of `b`
/// leaves behind, and for a source whose deletion was interrupted after copying it to `b`.
pub fn is_partial_copy(s: &dyn Storage, a: &StoragePath, b: &StoragePath) -> Result<bool> {
    let (Some(ma), Some(mb)) = (s.metadata(a)?, s.metadata(b)?) else { return Ok(false) };
    if ma.is_dir() != mb.is_dir() {
        return Ok(false);
    }
    if ma.is_dir() {
        for e in s.list_dir(a)? {
            if !is_partial_copy(s, &a.join(&e.name)?, &b.join(&e.name)?)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if ma.size > mb.size {
        return Ok(false);
    }
    let mut ra = std::io::BufReader::with_capacity(CHUNK, s.open_read(a)?);
    let mut rb = s.open_read(b)?;
    let mut buf = Vec::new();
    loop {
        let chunk = ra.fill_buf()?;
        if chunk.is_empty() {
            return Ok(true);
        }
        let n = chunk.len();
        buf.resize(n, 0);
        match rb.read_exact(&mut buf) {
            Ok(()) if buf == chunk => ra.consume(n),
            Ok(()) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(e) => return Err(e.into()),
        }
    }
}

/// Removes a file or a directory with its contents.
pub fn remove(s: &dyn Storage, p: &StoragePath) -> Result<()> {
    if is_dir(s, p)? { s.remove_dir_all(p) } else { s.remove_file(p) }
}

/// Copies a file within one storage.
pub fn copy_file(s: &dyn Storage, from: &StoragePath, to: &StoragePath) -> Result<(u64, String)> {
    let mut r = s.open_read(from)?;
    write_stream(s, to, &mut r, None)
}

/// Recursively lists files under `root` (paths include `root`). Directories that cannot be
/// read produce an error rather than being silently skipped.
pub fn walk_files(s: &dyn Storage, root: &StoragePath) -> Result<Vec<(StoragePath, EntryMeta)>> {
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for entry in s.list_dir(&dir)? {
            let child = dir.join(&entry.name)?;
            if entry.meta.is_dir() {
                stack.push(child);
            } else {
                out.push((child, entry.meta));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Moves a file or directory, creating destination parents.
pub fn move_path(s: &dyn Storage, from: &StoragePath, to: &StoragePath) -> Result<()> {
    if let Some(parent) = to.parent() {
        if !parent.is_root() {
            s.create_dir_all(&parent)?;
        }
    }
    s.rename(from, to)
}

/// Removes empty directories from `start` upwards, stopping at (and never removing) `stop`.
pub fn prune_empty_dirs(s: &dyn Storage, start: &StoragePath, stop: &StoragePath) -> Result<()> {
    let mut cur = Some(start.clone());
    while let Some(dir) = cur {
        if dir.is_root() || &dir == stop || !dir.starts_with(stop) {
            break;
        }
        match s.metadata(&dir)? {
            Some(m) if m.is_dir() => {
                if !s.list_dir(&dir)?.is_empty() {
                    break;
                }
                s.remove_dir(&dir)?;
            }
            Some(_) => break,
            None => {}
        }
        cur = dir.parent();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LocalStorage, MemoryStorage};

    fn exercise(s: &dyn Storage) {
        let p = StoragePath::parse("ultimate/mods/Test/fighter/a.bin").unwrap();
        write_bytes(s, &p, b"hello").unwrap();
        assert!(is_file(s, &p).unwrap());
        assert_eq!(read_to_vec(s, &p, 100).unwrap(), b"hello");
        write_atomic(s, &p, b"world!").unwrap();
        assert_eq!(read_to_string(s, &p, 100).unwrap(), "world!");
        assert!(read_to_vec(s, &p, 3).is_err());

        let files = walk_files(s, &StoragePath::parse("ultimate").unwrap()).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].1.size, 6);

        let moved = StoragePath::parse(".summ/disabled/x/a.bin").unwrap();
        move_path(s, &p, &moved).unwrap();
        assert!(!exists(s, &p).unwrap());
        prune_empty_dirs(s, &p.parent().unwrap(), &StoragePath::parse("ultimate/mods").unwrap()).unwrap();
        assert!(!exists(s, &StoragePath::parse("ultimate/mods/Test").unwrap()).unwrap());
        assert!(exists(s, &StoragePath::parse("ultimate/mods").unwrap()).unwrap());

        let dir_from = StoragePath::parse(".summ/disabled/x").unwrap();
        let dir_to = StoragePath::parse(".summ/disabled/y").unwrap();
        s.rename(&dir_from, &dir_to).unwrap();
        assert!(is_file(s, &StoragePath::parse(".summ/disabled/y/a.bin").unwrap()).unwrap());

        assert!(s.rename(&dir_to, &StoragePath::parse("ultimate").unwrap()).is_err(), "rename must not overwrite");
        s.remove_dir_all(&StoragePath::parse(".summ").unwrap()).unwrap();
        assert!(!exists(s, &StoragePath::parse(".summ").unwrap()).unwrap());
        assert!(s.remove_dir_all(&StoragePath::root()).is_err());
    }

    #[test]
    fn memory_storage_semantics() {
        exercise(&MemoryStorage::new());
    }

    #[test]
    fn local_storage_semantics() {
        let dir = tempfile::tempdir().unwrap();
        let s = LocalStorage::new(dir.path());
        exercise(&s);
        let st = s.check().unwrap();
        assert!(st.readable && st.writable);
    }

    #[cfg(unix)]
    #[test]
    fn local_storage_refuses_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        let s = LocalStorage::new(dir.path());
        assert!(write_bytes(&s, &StoragePath::parse("link/evil").unwrap(), b"x").is_err());
    }
}
