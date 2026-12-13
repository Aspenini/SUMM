//! Journaled file transactions.
//!
//! Every step is recorded in the database journal *before* it is performed (write-ahead).
//! Rollback walks the journal backwards and undoes each step that actually happened, which
//! makes it safe to run after a crash at any point. Commit writes the receipts and closes the
//! journal in one SQLite transaction, then discards backups.

use std::collections::HashSet;
use std::io::Read;

use summ_core::{Result, StoragePath, SummError};
use summ_database::{Database, DbTx, JournalOp};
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
    pub fn begin(ctx: InstallContext<'a>, label: &str) -> Result<Txn<'a>> {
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
        let r = rollback_journal(self.ctx.storage, self.ctx.db, &self.id);
        if exists(self.ctx.storage, &self.backup_root).unwrap_or(false) {
            let _ = self.ctx.storage.remove_dir_all(&self.backup_root);
        }
        r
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

/// Undoes a transaction's journal (newest step first) and marks it rolled back. Problems
/// with individual steps are collected; the transaction stays open when anything could not
/// be undone so the next start retries.
fn rollback_journal(s: &dyn Storage, db: &Database, txn_id: &str) -> Result<()> {
    let entries = db.journal_entries(txn_id)?;
    let mut failures = Vec::new();
    for e in entries.iter().rev() {
        let path = match StoragePath::parse(&e.path) {
            Ok(p) => p,
            Err(err) => {
                failures.push(format!("{}: {err}", e.path));
                continue;
            }
        };
        let backup = e.backup.as_deref().map(StoragePath::parse).transpose();
        let step = (|| -> Result<()> {
            match e.op {
                JournalOp::Create => {
                    if let Some(m) = s.metadata(&path)? {
                        if m.is_file() {
                            s.remove_file(&path)?;
                        }
                    }
                }
                JournalOp::Backup => {
                    let backup = backup?.ok_or_else(|| SummError::Other("backup path missing".into()))?;
                    if exists(s, &backup)? {
                        if let Some(m) = s.metadata(&path)? {
                            if m.is_file() {
                                s.remove_file(&path)?;
                            }
                        }
                        ops::move_path(s, &backup, &path)?;
                    }
                }
                JournalOp::Move => {
                    let original = backup?.ok_or_else(|| SummError::Other("move origin missing".into()))?;
                    if exists(s, &path)? && !exists(s, &original)? {
                        ops::move_path(s, &path, &original)?;
                    }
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
        if let Err(err) = step {
            failures.push(format!("{:?} {}: {err}", e.op, e.path));
        }
    }
    if failures.is_empty() {
        db.finish_transaction(txn_id, "rolled_back")?;
        Ok(())
    } else {
        Err(SummError::Other(format!("rollback incomplete: {}", failures.join("; "))))
    }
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
    use summ_storage::MemoryStorage;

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
