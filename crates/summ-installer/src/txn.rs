//! Journaled file transactions.
//!
//! Every step is recorded in the database journal *before* it is performed (write-ahead).
//! Rollback walks the journal backwards and undoes each step that actually happened, which
//! makes it safe to run after a crash at any point. Commit writes the receipts and closes the
//! journal in one SQLite transaction, then discards backups.

use std::collections::HashSet;
use std::io::Read;

use summ_core::{Result, StoragePath, SummError};
use summ_database::{Database, DbTx, JournalEntry, JournalOp};
use summ_storage::{Storage, ops};

use crate::InstallContext;

pub struct Txn<'a> {
    ctx: InstallContext<'a>,
    pub id: String,
    backup_root: StoragePath,
    known_dirs: HashSet<String>,
    vacated: Vec<StoragePath>,
    finished: bool,
}

fn exists(s: &dyn Storage, p: &StoragePath) -> Result<bool> {
    Ok(s.metadata(p)?.is_some())
}

impl<'a> Txn<'a> {
    /// Starts a transaction. An earlier one whose rollback could not finish is retried first:
    /// undoing it after newer changes would overwrite them, so nothing starts until it is done.
    pub fn begin(ctx: InstallContext<'a>, label: &str) -> Result<Txn<'a>> {
        if has_open_transaction(&ctx)? {
            let report = recover(ctx)?;
            if has_open_transaction(&ctx)? {
                return Err(SummError::Storage(format!(
                    "an earlier operation must be undone before anything else can change; close the emulator and other programs using the SD card, then try again ({})",
                    report.join("; ")
                )));
            }
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        ctx.db.begin_transaction(&id, ctx.emulator_id, label)?;
        let backup_root = StoragePath::parse(summ_core::SUMM_BACKUP_DIR)?.join(&id)?;
        Ok(Txn { ctx, id, backup_root, known_dirs: HashSet::new(), vacated: Vec::new(), finished: false })
    }

    pub fn storage(&self) -> &'a dyn Storage {
        self.ctx.storage
    }

    /// Creates missing ancestors of `p`, journaling each so rollback removes them again.
    fn ensure_parent(&mut self, p: &StoragePath) -> Result<()> {
        let Some(parent) = p.parent() else { return Ok(()) };
        if parent.is_root() || self.known_dirs.contains(parent.as_str()) {
            return Ok(());
        }
        let mut chain = Vec::new();
        let mut cur = Some(parent);
        while let Some(d) = cur {
            if d.is_root() || self.known_dirs.contains(d.as_str()) {
                break;
            }
            match self.ctx.storage.metadata(&d)? {
                Some(m) if m.is_dir() => {
                    self.known_dirs.insert(d.as_str().to_string());
                    break;
                }
                Some(_) => return Err(SummError::Conflict(format!("{d} exists and is not a directory"))),
                None => {}
            }
            cur = d.parent();
            chain.push(d);
        }
        for d in chain.into_iter().rev() {
            self.ctx.db.journal(&self.id, JournalOp::MkDir, d.as_str(), None)?;
            self.ctx.storage.create_dir_all(&d)?;
            self.known_dirs.insert(d.as_str().to_string());
        }
        Ok(())
    }

    /// Writes a new file. Fails if `dest` exists: callers move existing files aside first.
    pub fn write_new(&mut self, dest: &StoragePath, reader: &mut dyn Read, progress: Option<ops::CopyProgress<'_>>) -> Result<(u64, String)> {
        if exists(self.ctx.storage, dest)? {
            return Err(SummError::Conflict(format!("{dest} appeared while installing; nothing was overwritten")));
        }
        self.ensure_parent(dest)?;
        self.ctx.db.journal(&self.id, JournalOp::Create, dest.as_str(), None)?;
        ops::write_stream(self.ctx.storage, dest, reader, progress)
    }

    /// Moves an existing file into this transaction's backup area. It is deleted on commit
    /// and restored on rollback.
    pub fn backup(&mut self, path: &StoragePath) -> Result<()> {
        let backup = self.backup_root.join_path(path);
        if let Some(parent) = backup.parent() {
            self.ctx.storage.create_dir_all(&parent)?;
        }
        self.ctx.db.journal(&self.id, JournalOp::Backup, path.as_str(), Some(backup.as_str()))?;
        self.ctx.storage.rename(path, &backup)?;
        if let Some(p) = path.parent() {
            self.vacated.push(p);
        }
        Ok(())
    }

    /// Moves a file or directory; rollback moves it back. `to` must not exist.
    pub fn move_to(&mut self, from: &StoragePath, to: &StoragePath) -> Result<()> {
        if exists(self.ctx.storage, to)? {
            return Err(SummError::Conflict(format!("{to} already exists")));
        }
        self.ensure_parent(to)?;
        self.ctx.db.journal(&self.id, JournalOp::Move, to.as_str(), Some(from.as_str()))?;
        self.ctx.storage.rename(from, to)?;
        if let Some(p) = from.parent() {
            self.vacated.push(p);
        }
        Ok(())
    }

    /// Commits: `receipts` runs inside the SQLite transaction that closes the journal, so
    /// database state and files change together.
    pub fn commit<T>(mut self, receipts: impl FnOnce(&DbTx<'_>) -> std::result::Result<T, summ_database::DbError>) -> Result<T> {
        let id = self.id.clone();
        let result = self.ctx.db.with_tx(|tx| {
            let r = receipts(tx)?;
            Database::finish_transaction_tx(tx, &id, "committed")?;
            Ok(r)
        });
        match result {
            Ok(v) => {
                self.finished = true;
                self.cleanup_after_commit();
                Ok(v)
            }
            Err(e) => {
                let _ = self.rollback_inner();
                Err(e)
            }
        }
    }

    fn cleanup_after_commit(&mut self) {
        let s = self.ctx.storage;
        if let Ok(true) = exists(s, &self.backup_root) {
            if let Err(e) = s.remove_dir_all(&self.backup_root) {
                tracing::warn!("could not remove backup {}: {e}", self.backup_root);
            }
        }
        let mut vacated = std::mem::take(&mut self.vacated);
        vacated.sort();
        vacated.dedup();
        for dir in vacated.into_iter().rev() {
            let stop = self.ctx.prune_stop(&dir);
            if let Err(e) = ops::prune_empty_dirs(s, &dir, &stop) {
                tracing::debug!("prune {dir}: {e}");
            }
        }
        let backups = StoragePath::parse(summ_core::SUMM_BACKUP_DIR).expect("static path");
        let _ = ops::prune_empty_dirs(s, &backups, &StoragePath::root());
    }

    /// Undoes everything done so far.
    pub fn rollback(mut self) -> Result<()> {
        self.rollback_inner()
    }

    fn rollback_inner(&mut self) -> Result<()> {
        self.finished = true;
        // On failure the backups are the only copy of the user's files: keep them for the retry.
        rollback_journal(self.ctx.storage, self.ctx.db, &self.id)?;
        if exists(self.ctx.storage, &self.backup_root).unwrap_or(false) {
            let _ = self.ctx.storage.remove_dir_all(&self.backup_root);
        }
        Ok(())
    }
}

impl Drop for Txn<'_> {
    fn drop(&mut self) {
        if !self.finished {
            if let Err(e) = self.rollback_inner() {
                tracing::error!("rollback of transaction {} failed: {e}", self.id);
            }
        }
    }
}

fn has_open_transaction(ctx: &InstallContext<'_>) -> Result<bool> {
    Ok(ctx.db.open_transactions()?.iter().any(|t| t.emulator_id == ctx.emulator_id))
}

/// Whether an earlier rollback attempt already put the original file back at `path`, which
/// a step in `earlier` had moved away. The file there is then not the one we created.
fn original_restored(s: &dyn Storage, earlier: &[JournalEntry], path: &StoragePath) -> Result<bool> {
    for e in earlier.iter().rev() {
        let Some(other) = e.backup.as_deref() else { continue };
        let (origin, holder) = match e.op {
            JournalOp::Backup => (e.path.as_str(), other),
            JournalOp::Move => (other, e.path.as_str()),
            JournalOp::Create | JournalOp::MkDir => continue,
        };
        if path.starts_with(&StoragePath::parse(origin)?) {
            return Ok(!exists(s, &StoragePath::parse(holder)?)?);
        }
    }
    Ok(false)
}

/// Moves `moved` back to `original`, where it came from.
///
/// Some storage (Android document providers) moves by copying and then deleting, so when that
/// was interrupted both exist and either may be incomplete. The one that contains the other is
/// kept. If neither does, the file at `original` is not ours and is put in `aside`.
fn undo_move(s: &dyn Storage, moved: &StoragePath, original: &StoragePath, aside: &StoragePath) -> Result<()> {
    if !exists(s, moved)? {
        return Ok(());
    }
    if exists(s, original)? {
        if ops::is_partial_copy(s, moved, original)? {
            return ops::remove(s, moved);
        }
        if ops::is_partial_copy(s, original, moved)? {
            ops::remove(s, original)?;
        } else {
            // Setting it aside may itself have been interrupted earlier.
            if ops::is_partial_copy(s, aside, original)? {
                ops::remove(s, aside)?;
            }
            if ops::is_partial_copy(s, original, aside)? {
                ops::remove(s, original)?;
            } else {
                ops::move_path(s, original, aside)?;
            }
        }
    }
    ops::move_path(s, moved, original)
}

/// Undoes a transaction's journal (newest step first) and marks it rolled back. Steps depend
/// on the ones after them being undone, so it stops at the first failure and leaves the
/// transaction open. Running it again continues safely from there.
fn rollback_journal(s: &dyn Storage, db: &Database, txn_id: &str) -> Result<()> {
    let entries = db.journal_entries(txn_id)?;
    let aside = StoragePath::parse(crate::REPLACED_DIR)?.join(&format!("{txn_id}-recovered"))?;
    for (i, e) in entries.iter().enumerate().rev() {
        let step = (|| -> Result<()> {
            let path = StoragePath::parse(&e.path)?;
            let backup = e.backup.as_deref().map(StoragePath::parse).transpose();
            match e.op {
                JournalOp::Create => {
                    if original_restored(s, &entries[..i], &path)? {
                        return Ok(());
                    }
                    if let Some(m) = s.metadata(&path)? {
                        if m.is_file() {
                            s.remove_file(&path)?;
                        }
                    }
                }
                JournalOp::Backup => {
                    let backup = backup?.ok_or_else(|| SummError::Other("backup path missing".into()))?;
                    undo_move(s, &backup, &path, &aside.join_path(&path))?;
                }
                JournalOp::Move => {
                    let original = backup?.ok_or_else(|| SummError::Other("move origin missing".into()))?;
                    undo_move(s, &path, &original, &aside.join_path(&original))?;
                }
                JournalOp::MkDir => {
                    if let Some(m) = s.metadata(&path)? {
                        if m.is_dir() && s.list_dir(&path)?.is_empty() {
                            s.remove_dir(&path)?;
                        }
                    }
                }
            }
            Ok(())
        })();
        match step {
            Ok(()) => {}
            // A leftover empty directory is harmless and must not block the rollback.
            Err(err) if e.op == JournalOp::MkDir => tracing::warn!("could not remove directory {}: {err}", e.path),
            Err(err) => return Err(SummError::Other(format!("rollback incomplete: {:?} {}: {err}", e.op, e.path))),
        }
    }
    db.finish_transaction(txn_id, "rolled_back")
}

/// Rolls back transactions an earlier run left open (crash, power loss, app killed) and
/// removes stale backups. Returns descriptions of what was recovered.
pub fn recover(ctx: InstallContext<'_>) -> Result<Vec<String>> {
    let mut report = Vec::new();
    for t in ctx.db.open_transactions()? {
        if t.emulator_id != ctx.emulator_id {
            continue;
        }
        match rollback_journal(ctx.storage, ctx.db, &t.txn_id) {
            Ok(()) => report.push(format!("Rolled back interrupted operation \"{}\"", t.label)),
            Err(e) => report.push(format!("Could not fully roll back \"{}\": {e}", t.label)),
        }
    }
    let backups = StoragePath::parse(summ_core::SUMM_BACKUP_DIR)?;
    if ops::is_dir(ctx.storage, &backups)? {
        for entry in ctx.storage.list_dir(&backups)? {
            if ctx.db.transaction_state(&entry.name)?.as_deref() == Some("open") {
                continue;
            }
            let p = backups.join(&entry.name)?;
            if entry.meta.is_dir() {
                ctx.storage.remove_dir_all(&p)?;
            } else {
                ctx.storage.remove_file(&p)?;
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use summ_emulators::ModLayout;
    use std::sync::Mutex;
    use summ_storage::{DirEntry, EntryMeta, MemoryStorage, StorageStatus, StorageWriter};

    /// Memory storage on which one path can be locked, like a file another program holds open.
    #[derive(Default)]
    struct LockingStorage {
        inner: MemoryStorage,
        locked: Mutex<Option<StoragePath>>,
    }

    impl LockingStorage {
        fn lock(&self, path: Option<&str>) {
            *self.locked.lock().unwrap() = path.map(p);
        }
        fn guard(&self, path: &StoragePath) -> Result<()> {
            match &*self.locked.lock().unwrap() {
                Some(l) if l == path => Err(SummError::Storage(format!("{path} is in use"))),
                _ => Ok(()),
            }
        }
    }

    impl Storage for LockingStorage {
        fn describe(&self) -> String {
            self.inner.describe()
        }
        fn check(&self) -> Result<StorageStatus> {
            self.inner.check()
        }
        fn metadata(&self, path: &StoragePath) -> Result<Option<EntryMeta>> {
            self.inner.metadata(path)
        }
        fn list_dir(&self, path: &StoragePath) -> Result<Vec<DirEntry>> {
            self.inner.list_dir(path)
        }
        fn create_dir_all(&self, path: &StoragePath) -> Result<()> {
            self.inner.create_dir_all(path)
        }
        fn open_read(&self, path: &StoragePath) -> Result<Box<dyn Read + Send>> {
            self.inner.open_read(path)
        }
        fn open_write(&self, path: &StoragePath) -> Result<Box<dyn StorageWriter>> {
            self.inner.open_write(path)
        }
        fn rename(&self, from: &StoragePath, to: &StoragePath) -> Result<()> {
            self.guard(from)?;
            self.guard(to)?;
            self.inner.rename(from, to)
        }
        fn remove_file(&self, path: &StoragePath) -> Result<()> {
            self.guard(path)?;
            self.inner.remove_file(path)
        }
        fn remove_dir(&self, path: &StoragePath) -> Result<()> {
            self.guard(path)?;
            self.inner.remove_dir(path)
        }
        fn remove_dir_all(&self, path: &StoragePath) -> Result<()> {
            self.inner.remove_dir_all(path)
        }
        fn free_space(&self) -> Option<u64> {
            None
        }
    }

    #[test]
    fn failed_rollback_keeps_backups_until_a_retry_succeeds() {
        // Each case locks a different step: undoing the first or second file's changes.
        for locked in ["a.txt", "b.txt"] {
            let s = LockingStorage::default();
            let db = Database::open_in_memory().unwrap();
            let layout = ModLayout::standard();
            let ctx = InstallContext { storage: &s, db: &db, emulator_id: "e", layout: &layout };
            ops::write_bytes(&s, &p("a.txt"), b"old a").unwrap();
            ops::write_bytes(&s, &p("b.txt"), b"old b").unwrap();
            let before = s.inner.files();

            let mut t = Txn::begin(ctx, "test").unwrap();
            for f in ["a.txt", "b.txt"] {
                t.backup(&p(f)).unwrap();
                t.write_new(&p(f), &mut &b"new"[..], None).unwrap();
            }
            s.lock(Some(locked));
            assert!(t.rollback().is_err());
            assert_eq!(db.open_transactions().unwrap().len(), 1);

            // Nothing new may start while the old operation is half undone.
            assert!(Txn::begin(ctx, "next").is_err());
            assert_eq!(db.open_transactions().unwrap().len(), 1);

            // Once the file is free, the next operation finishes the rollback first.
            s.lock(None);
            Txn::begin(ctx, "next").unwrap().rollback().unwrap();
            assert_eq!(s.inner.files(), before, "locked: {locked}");
            assert!(db.open_transactions().unwrap().is_empty());
        }
    }

    #[test]
    fn interrupted_moves_keep_the_complete_copy() {
        // (left at the original path, left at the destination, recovered)
        let cases: &[(&[u8], &[u8], &[u8])] = &[
            (b"whole", b"", b"whole"),
            (b"whole", b"who", b"whole"),
            (b"whole", b"whole", b"whole"),
            (b"who", b"whole", b"whole"),
            (b"user's own", b"whole", b"whole"),
        ];
        for (original, moved, recovered) in cases {
            let s = MemoryStorage::new();
            let db = Database::open_in_memory().unwrap();
            let layout = ModLayout::standard();
            let ctx = InstallContext { storage: &s, db: &db, emulator_id: "e", layout: &layout };
            ops::write_bytes(&s, &p("file"), b"whole").unwrap();
            ops::write_bytes(&s, &p("dir/sub/f"), b"whole").unwrap();
            let mut t = Txn::begin(ctx, "crash").unwrap();
            t.backup(&p("file")).unwrap();
            t.move_to(&p("dir"), &p("elsewhere/dir")).unwrap();
            let backup = t.backup_root.join("file").unwrap();
            std::mem::forget(t);
            for (at, data) in [(p("file"), original), (backup, moved), (p("dir/sub/f"), original), (p("elsewhere/dir/sub/f"), moved)] {
                ops::write_bytes(&s, &at, data).unwrap();
            }

            recover(ctx).unwrap();
            assert!(db.open_transactions().unwrap().is_empty());
            let mut files = s.files();
            assert_eq!(files.remove("file").as_deref(), Some(*recovered));
            assert_eq!(files.remove("dir/sub/f").as_deref(), Some(*recovered));
            // Unrelated files that appeared meanwhile are set aside, never deleted.
            let expected = if original.starts_with(b"user") { 2 } else { 0 };
            assert_eq!(files.len(), expected, "{files:?}");
            assert!(files.iter().all(|(k, v)| k.starts_with(".summ/replaced/") && v == original));
        }
    }

    #[test]
    fn leftover_directory_does_not_block_rollback() {
        let s = LockingStorage::default();
        let db = Database::open_in_memory().unwrap();
        let layout = ModLayout::standard();
        let ctx = InstallContext { storage: &s, db: &db, emulator_id: "e", layout: &layout };
        let mut t = Txn::begin(ctx, "test").unwrap();
        t.write_new(&p("dir/a.txt"), &mut &b"a"[..], None).unwrap();
        s.lock(Some("dir"));
        t.rollback().unwrap();
        assert!(s.inner.files().is_empty());
        assert!(db.open_transactions().unwrap().is_empty());
    }

    fn p(s: &str) -> StoragePath {
        StoragePath::parse(s).unwrap()
    }

    #[test]
    fn rollback_restores_everything() {
        let s = MemoryStorage::new();
        let db = Database::open_in_memory().unwrap();
        let layout = ModLayout::standard();
        let ctx = InstallContext { storage: &s, db: &db, emulator_id: "e", layout: &layout };
        ops::write_bytes(&s, &p("ultimate/mods/A/x.bin"), b"old").unwrap();
        ops::write_bytes(&s, &p("keep/y.bin"), b"y").unwrap();
        let before = s.files();

        let mut t = Txn::begin(ctx, "test").unwrap();
        t.backup(&p("ultimate/mods/A/x.bin")).unwrap();
        t.write_new(&p("ultimate/mods/A/x.bin"), &mut &b"new"[..], None).unwrap();
        t.write_new(&p("ultimate/mods/B/deep/z.bin"), &mut &b"z"[..], None).unwrap();
        t.move_to(&p("keep/y.bin"), &p(".summ/disabled/m/keep/y.bin")).unwrap();
        t.rollback().unwrap();

        assert_eq!(s.files(), before);
        assert!(!ops::exists(&s, &p("ultimate/mods/B")).unwrap());
        assert!(db.open_transactions().unwrap().is_empty());
    }

    #[test]
    fn crash_recovery_and_commit() {
        let s = MemoryStorage::new();
        let db = Database::open_in_memory().unwrap();
        let layout = ModLayout::standard();
        let ctx = InstallContext { storage: &s, db: &db, emulator_id: "e", layout: &layout };
        ops::write_bytes(&s, &p("a.txt"), b"a").unwrap();
        let before = s.files();
        {
            let mut t = Txn::begin(ctx, "crash").unwrap();
            t.backup(&p("a.txt")).unwrap();
            t.write_new(&p("a.txt"), &mut &b"b"[..], None).unwrap();
            // Simulate a crash: the transaction is never finished and Drop does not run.
            std::mem::forget(t);
        }
        assert_eq!(db.open_transactions().unwrap().len(), 1);
        let report = recover(ctx).unwrap();
        assert_eq!(report.len(), 1);
        assert_eq!(s.files(), before);

        let mut t = Txn::begin(ctx, "ok").unwrap();
        t.backup(&p("a.txt")).unwrap();
        t.write_new(&p("a.txt"), &mut &b"c"[..], None).unwrap();
        t.commit(|_| Ok(())).unwrap();
        assert_eq!(ops::read_to_string(&s, &p("a.txt"), 10).unwrap(), "c");
        assert!(!ops::exists(&s, &p(".summ/backups")).unwrap());
    }
}
