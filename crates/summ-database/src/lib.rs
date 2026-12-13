//! SQLite persistence: installation receipts, file ownership, transaction journal,
//! profiles, downloads, settings and HTTP caches.
//!
//! All state is scoped by emulator installation (`emulator_id`) because each emulator
//! installation has its own virtual SD card.

mod schema;

use std::path::Path;

use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use summ_core::model::{ModKind, ModOrigin, RelationKind};
use summ_core::{Result, SummError};

/// The SQLite transaction type passed to [`Database::with_tx`] closures.
pub use rusqlite::Transaction as DbTx;
/// Error type returned inside [`Database::with_tx`] closures.
pub use rusqlite::Error as DbError;

fn db_err(e: rusqlite::Error) -> SummError {
    SummError::Database(e.to_string())
}

pub struct Database {
    conn: Mutex<Connection>,
}

/// A mod installation receipt.
#[derive(Clone, Debug, PartialEq)]
pub struct ModRecord {
    pub id: String,
    pub emulator_id: String,
    pub name: String,
    pub kind: ModKind,
    pub origin: ModOrigin,
    pub version: Option<String>,
    pub enabled: bool,
    pub installed_at: i64,
    pub updated_at: i64,
    pub gb_mod_id: Option<u64>,
    pub gb_file_id: Option<u64>,
    pub gb_file_md5: Option<String>,
    pub gb_date_updated: Option<i64>,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub notes: Option<String>,
    pub priority: i32,
    pub source_name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerType {
    Mod,
    Framework,
}

impl OwnerType {
    fn as_str(&self) -> &'static str {
        match self {
            OwnerType::Mod => "mod",
            OwnerType::Framework => "framework",
        }
    }
    fn parse(s: &str) -> OwnerType {
        if s == "framework" { OwnerType::Framework } else { OwnerType::Mod }
    }
}

/// One file SUMM installed and therefore owns.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedFile {
    pub emulator_id: String,
    pub path: String,
    pub owner_type: OwnerType,
    pub owner_id: String,
    pub size: u64,
    pub sha256: String,
    /// Moved into the SUMM stash because its owner is disabled.
    pub stashed: bool,
}

/// A mod's file that another mod overwrote. The original is kept at `stash_path` and is
/// restored when the overwriting mod (`by_owner_id`) is uninstalled.
#[derive(Clone, Debug, PartialEq)]
pub struct ShadowedFile {
    pub emulator_id: String,
    pub path: String,
    pub owner_id: String,
    pub by_owner_id: String,
    pub stash_path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrameworkRecord {
    pub emulator_id: String,
    pub framework_id: String,
    pub version: String,
    pub installed_at: i64,
    pub asset_sha256: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RelationRecord {
    pub id: i64,
    pub mod_id: String,
    pub kind: RelationKind,
    pub target_name: String,
    pub target_url: Option<String>,
    pub target_mod_id: Option<String>,
    pub target_framework: Option<String>,
    pub source: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileRecord {
    pub id: String,
    pub emulator_id: String,
    pub name: String,
    pub description: Option<String>,
    pub frameworks_json: String,
    pub plugin_config: Option<String>,
    pub arc_workspace: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub mod_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalOp {
    /// A file was created; rollback deletes it.
    Create,
    /// An existing file was moved to `backup`; rollback moves it back.
    Backup,
    /// A file was moved (stash/restore); rollback moves it from `path` back to `backup`.
    Move,
    /// A directory was created; rollback removes it if empty.
    MkDir,
}

impl JournalOp {
    fn as_str(&self) -> &'static str {
        match self {
            JournalOp::Create => "create",
            JournalOp::Backup => "backup",
            JournalOp::Move => "move",
            JournalOp::MkDir => "mkdir",
        }
    }
    fn parse(s: &str) -> JournalOp {
        match s {
            "backup" => JournalOp::Backup,
            "move" => JournalOp::Move,
            "mkdir" => JournalOp::MkDir,
            _ => JournalOp::Create,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct JournalEntry {
    pub txn_id: String,
    pub seq: i64,
    pub op: JournalOp,
    pub path: String,
    pub backup: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransactionRecord {
    pub txn_id: String,
    pub emulator_id: String,
    pub label: String,
    pub state: String,
    pub created_at: i64,
}

fn enum_to_str<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn enum_from_str<T: DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(s.to_string())).ok()
}

fn path_key(p: &str) -> String {
    p.to_lowercase()
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory().map_err(db_err)?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;",
        )
        .map_err(db_err)?;
        schema::migrate(&conn)?;
        Ok(Database { conn: Mutex::new(conn) })
    }

    /// Runs `f` inside one SQLite transaction.
    pub fn with_tx<T>(&self, f: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<T>) -> Result<T> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction().map_err(db_err)?;
        let out = f(&tx).map_err(db_err)?;
        tx.commit().map_err(db_err)?;
        Ok(out)
    }

    // ------------------------------------------------------------------ key/value

    pub fn get_value(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .lock()
            .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .map_err(db_err)
    }

    pub fn set_value(&self, key: &str, value: &str) -> Result<()> {
        self.conn
            .lock()
            .execute(
                "INSERT INTO kv(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_value(&self, key: &str) -> Result<()> {
        self.conn.lock().execute("DELETE FROM kv WHERE key = ?1", [key]).map_err(db_err)?;
        Ok(())
    }

    pub fn get_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        match self.get_value(key)? {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    pub fn set_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.set_value(key, &serde_json::to_string(value)?)
    }

    // ------------------------------------------------------------------ emulators

    pub fn upsert_emulator(&self, id: &str, json: &str) -> Result<()> {
        self.conn
            .lock()
            .execute(
                "INSERT INTO emulators(id, json, updated_at) VALUES(?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET json = excluded.json, updated_at = excluded.updated_at",
                params![id, json, summ_core::now_unix()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn list_emulators(&self) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock();
        let mut st = conn.prepare("SELECT id, json FROM emulators ORDER BY updated_at DESC").map_err(db_err)?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    pub fn delete_emulator(&self, id: &str) -> Result<()> {
        self.conn.lock().execute("DELETE FROM emulators WHERE id = ?1", [id]).map_err(db_err)?;
        Ok(())
    }

    // ------------------------------------------------------------------ mods

    fn row_to_mod(r: &rusqlite::Row<'_>) -> rusqlite::Result<ModRecord> {
        let kind: String = r.get("kind")?;
        let origin: String = r.get("origin")?;
        Ok(ModRecord {
            id: r.get("id")?,
            emulator_id: r.get("emulator_id")?,
            name: r.get("name")?,
            kind: enum_from_str(&kind).unwrap_or(ModKind::Unknown),
            origin: enum_from_str(&origin).unwrap_or(ModOrigin::LocalArchive),
            version: r.get("version")?,
            enabled: r.get::<_, i64>("enabled")? != 0,
            installed_at: r.get("installed_at")?,
            updated_at: r.get("updated_at")?,
            gb_mod_id: r.get::<_, Option<i64>>("gb_mod_id")?.map(|v| v as u64),
            gb_file_id: r.get::<_, Option<i64>>("gb_file_id")?.map(|v| v as u64),
            gb_file_md5: r.get("gb_file_md5")?,
            gb_date_updated: r.get("gb_date_updated")?,
            latest_version: r.get("latest_version")?,
            update_available: r.get::<_, i64>("update_available")? != 0,
            notes: r.get("notes")?,
            priority: r.get("priority")?,
            source_name: r.get("source_name")?,
        })
    }

    pub fn upsert_mod_tx(tx: &rusqlite::Transaction<'_>, m: &ModRecord) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO mods(id, emulator_id, name, kind, origin, version, enabled, installed_at, updated_at,
                gb_mod_id, gb_file_id, gb_file_md5, gb_date_updated, latest_version, update_available, notes,
                priority, source_name)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, kind = excluded.kind, origin = excluded.origin,
                version = excluded.version, enabled = excluded.enabled, updated_at = excluded.updated_at,
                gb_mod_id = excluded.gb_mod_id, gb_file_id = excluded.gb_file_id, gb_file_md5 = excluded.gb_file_md5,
                gb_date_updated = excluded.gb_date_updated, latest_version = excluded.latest_version,
                update_available = excluded.update_available, notes = excluded.notes, priority = excluded.priority,
                source_name = excluded.source_name",
            params![
                m.id,
                m.emulator_id,
                m.name,
                enum_to_str(&m.kind),
                enum_to_str(&m.origin),
                m.version,
                m.enabled as i64,
                m.installed_at,
                m.updated_at,
                m.gb_mod_id.map(|v| v as i64),
                m.gb_file_id.map(|v| v as i64),
                m.gb_file_md5,
                m.gb_date_updated,
                m.latest_version,
                m.update_available as i64,
                m.notes,
                m.priority,
                m.source_name,
            ],
        )?;
        Ok(())
    }

    pub fn upsert_mod(&self, m: &ModRecord) -> Result<()> {
        self.with_tx(|tx| Self::upsert_mod_tx(tx, m))
    }

    pub fn get_mod(&self, id: &str) -> Result<Option<ModRecord>> {
        self.conn
            .lock()
            .query_row("SELECT * FROM mods WHERE id = ?1", [id], Self::row_to_mod)
            .optional()
            .map_err(db_err)
    }

    pub fn list_mods(&self, emulator_id: &str) -> Result<Vec<ModRecord>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare("SELECT * FROM mods WHERE emulator_id = ?1 ORDER BY priority DESC, name COLLATE NOCASE")
            .map_err(db_err)?;
        let rows = st.query_map([emulator_id], Self::row_to_mod).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    pub fn find_mod_by_gb(&self, emulator_id: &str, gb_mod_id: u64) -> Result<Vec<ModRecord>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare("SELECT * FROM mods WHERE emulator_id = ?1 AND gb_mod_id = ?2")
            .map_err(db_err)?;
        let rows = st.query_map(params![emulator_id, gb_mod_id as i64], Self::row_to_mod).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    pub fn set_mod_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        self.conn
            .lock()
            .execute(
                "UPDATE mods SET enabled = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, enabled as i64, summ_core::now_unix()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn set_mod_update_info(&self, id: &str, latest: Option<&str>, available: bool, gb_updated: Option<i64>) -> Result<()> {
        self.conn
            .lock()
            .execute(
                "UPDATE mods SET latest_version = ?2, update_available = ?3,
                    gb_date_updated = COALESCE(gb_date_updated, ?4) WHERE id = ?1",
                params![id, latest, available as i64, gb_updated],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn delete_mod_tx(tx: &rusqlite::Transaction<'_>, id: &str) -> rusqlite::Result<()> {
        tx.execute("DELETE FROM owned_files WHERE owner_type = 'mod' AND owner_id = ?1", [id])?;
        tx.execute("DELETE FROM relations WHERE mod_id = ?1", [id])?;
        tx.execute("DELETE FROM profile_mods WHERE mod_id = ?1", [id])?;
        tx.execute("DELETE FROM shadowed_files WHERE owner_id = ?1", [id])?;
        tx.execute("DELETE FROM mods WHERE id = ?1", [id])?;
        Ok(())
    }

    // ------------------------------------------------------------------ owned files

    fn row_to_owned(r: &rusqlite::Row<'_>) -> rusqlite::Result<OwnedFile> {
        Ok(OwnedFile {
            emulator_id: r.get("emulator_id")?,
            path: r.get("path")?,
            owner_type: OwnerType::parse(&r.get::<_, String>("owner_type")?),
            owner_id: r.get("owner_id")?,
            size: r.get::<_, i64>("size")? as u64,
            sha256: r.get("sha256")?,
            stashed: r.get::<_, i64>("stashed")? != 0,
        })
    }

    pub fn put_owned_file_tx(tx: &rusqlite::Transaction<'_>, f: &OwnedFile) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO owned_files(emulator_id, path_key, path, owner_type, owner_id, size, sha256, stashed)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(emulator_id, path_key) DO UPDATE SET path = excluded.path, owner_type = excluded.owner_type,
                owner_id = excluded.owner_id, size = excluded.size, sha256 = excluded.sha256, stashed = excluded.stashed",
            params![
                f.emulator_id,
                path_key(&f.path),
                f.path,
                f.owner_type.as_str(),
                f.owner_id,
                f.size as i64,
                f.sha256,
                f.stashed as i64
            ],
        )?;
        Ok(())
    }

    pub fn delete_owned_file_tx(tx: &rusqlite::Transaction<'_>, emulator_id: &str, path: &str) -> rusqlite::Result<()> {
        tx.execute(
            "DELETE FROM owned_files WHERE emulator_id = ?1 AND path_key = ?2",
            params![emulator_id, path_key(path)],
        )?;
        Ok(())
    }

    pub fn set_owner_stashed_tx(tx: &rusqlite::Transaction<'_>, owner_type: OwnerType, owner_id: &str, stashed: bool) -> rusqlite::Result<()> {
        tx.execute(
            "UPDATE owned_files SET stashed = ?3 WHERE owner_type = ?1 AND owner_id = ?2",
            params![owner_type.as_str(), owner_id, stashed as i64],
        )?;
        Ok(())
    }

    pub fn owner_of(&self, emulator_id: &str, path: &str) -> Result<Option<OwnedFile>> {
        self.conn
            .lock()
            .query_row(
                "SELECT * FROM owned_files WHERE emulator_id = ?1 AND path_key = ?2",
                params![emulator_id, path_key(path)],
                Self::row_to_owned,
            )
            .optional()
            .map_err(db_err)
    }

    pub fn files_of(&self, owner_type: OwnerType, owner_id: &str) -> Result<Vec<OwnedFile>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare("SELECT * FROM owned_files WHERE owner_type = ?1 AND owner_id = ?2 ORDER BY path")
            .map_err(db_err)?;
        let rows = st.query_map(params![owner_type.as_str(), owner_id], Self::row_to_owned).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    pub fn all_owned_files(&self, emulator_id: &str) -> Result<Vec<OwnedFile>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare("SELECT * FROM owned_files WHERE emulator_id = ?1 ORDER BY path")
            .map_err(db_err)?;
        let rows = st.query_map([emulator_id], Self::row_to_owned).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    // ------------------------------------------------------------------ frameworks

    pub fn put_framework_tx(tx: &rusqlite::Transaction<'_>, f: &FrameworkRecord) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO frameworks(emulator_id, framework_id, version, installed_at, asset_sha256)
             VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(emulator_id, framework_id) DO UPDATE SET version = excluded.version,
                installed_at = excluded.installed_at, asset_sha256 = excluded.asset_sha256",
            params![f.emulator_id, f.framework_id, f.version, f.installed_at, f.asset_sha256],
        )?;
        Ok(())
    }

    pub fn delete_framework_tx(tx: &rusqlite::Transaction<'_>, emulator_id: &str, framework_id: &str) -> rusqlite::Result<()> {
        let owner = format!("{emulator_id}:{framework_id}");
        tx.execute("DELETE FROM owned_files WHERE owner_type = 'framework' AND owner_id = ?1", [owner])?;
        tx.execute(
            "DELETE FROM frameworks WHERE emulator_id = ?1 AND framework_id = ?2",
            params![emulator_id, framework_id],
        )?;
        Ok(())
    }

    pub fn list_frameworks(&self, emulator_id: &str) -> Result<Vec<FrameworkRecord>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare("SELECT emulator_id, framework_id, version, installed_at, asset_sha256 FROM frameworks WHERE emulator_id = ?1")
            .map_err(db_err)?;
        let rows = st
            .query_map([emulator_id], |r| {
                Ok(FrameworkRecord {
                    emulator_id: r.get(0)?,
                    framework_id: r.get(1)?,
                    version: r.get(2)?,
                    installed_at: r.get(3)?,
                    asset_sha256: r.get(4)?,
                })
            })
            .map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    // ------------------------------------------------------------------ relations

    pub fn add_relation(&self, r: &RelationRecord) -> Result<i64> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO relations(mod_id, kind, target_name, target_url, target_mod_id, target_framework, source, detail)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                r.mod_id,
                enum_to_str(&r.kind),
                r.target_name,
                r.target_url,
                r.target_mod_id,
                r.target_framework,
                r.source,
                r.detail
            ],
        )
        .map_err(db_err)?;
        Ok(conn.last_insert_rowid())
    }

    pub fn replace_relations_from_source(&self, mod_id: &str, source: &str, rels: &[RelationRecord]) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute("DELETE FROM relations WHERE mod_id = ?1 AND source = ?2", params![mod_id, source])?;
            for r in rels {
                tx.execute(
                    "INSERT INTO relations(mod_id, kind, target_name, target_url, target_mod_id, target_framework, source, detail)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        mod_id,
                        enum_to_str(&r.kind),
                        r.target_name,
                        r.target_url,
                        r.target_mod_id,
                        r.target_framework,
                        source,
                        r.detail
                    ],
                )?;
            }
            Ok(())
        })
    }

    pub fn delete_relation(&self, id: i64) -> Result<()> {
        self.conn.lock().execute("DELETE FROM relations WHERE id = ?1", [id]).map_err(db_err)?;
        Ok(())
    }

    pub fn relations_of(&self, mod_id: &str) -> Result<Vec<RelationRecord>> {
        let conn = self.conn.lock();
        let mut st = conn.prepare("SELECT * FROM relations WHERE mod_id = ?1 ORDER BY id").map_err(db_err)?;
        let rows = st
            .query_map([mod_id], |r| {
                Ok(RelationRecord {
                    id: r.get("id")?,
                    mod_id: r.get("mod_id")?,
                    kind: enum_from_str(&r.get::<_, String>("kind")?).unwrap_or(RelationKind::Requires),
                    target_name: r.get("target_name")?,
                    target_url: r.get("target_url")?,
                    target_mod_id: r.get("target_mod_id")?,
                    target_framework: r.get("target_framework")?,
                    source: r.get("source")?,
                    detail: r.get("detail")?,
                })
            })
            .map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    // ------------------------------------------------------------------ profiles

    pub fn upsert_profile(&self, p: &ProfileRecord) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO profiles(id, emulator_id, name, description, frameworks_json, plugin_config, arc_workspace, created_at, updated_at)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET name = excluded.name, description = excluded.description,
                    frameworks_json = excluded.frameworks_json, plugin_config = excluded.plugin_config,
                    arc_workspace = excluded.arc_workspace, updated_at = excluded.updated_at",
                params![
                    p.id,
                    p.emulator_id,
                    p.name,
                    p.description,
                    p.frameworks_json,
                    p.plugin_config,
                    p.arc_workspace,
                    p.created_at,
                    p.updated_at
                ],
            )?;
            tx.execute("DELETE FROM profile_mods WHERE profile_id = ?1", [&p.id])?;
            for m in &p.mod_ids {
                tx.execute("INSERT OR IGNORE INTO profile_mods(profile_id, mod_id) VALUES(?1, ?2)", params![p.id, m])?;
            }
            Ok(())
        })
    }

    pub fn list_profiles(&self, emulator_id: &str) -> Result<Vec<ProfileRecord>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare("SELECT * FROM profiles WHERE emulator_id = ?1 ORDER BY name COLLATE NOCASE")
            .map_err(db_err)?;
        let mut profiles = st
            .query_map([emulator_id], |r| {
                Ok(ProfileRecord {
                    id: r.get("id")?,
                    emulator_id: r.get("emulator_id")?,
                    name: r.get("name")?,
                    description: r.get("description")?,
                    frameworks_json: r.get("frameworks_json")?,
                    plugin_config: r.get("plugin_config")?,
                    arc_workspace: r.get("arc_workspace")?,
                    created_at: r.get("created_at")?,
                    updated_at: r.get("updated_at")?,
                    mod_ids: Vec::new(),
                })
            })
            .map_err(db_err)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(db_err)?;
        let mut st = conn.prepare("SELECT mod_id FROM profile_mods WHERE profile_id = ?1").map_err(db_err)?;
        for p in &mut profiles {
            p.mod_ids = st
                .query_map([&p.id], |r| r.get(0))
                .map_err(db_err)?
                .collect::<rusqlite::Result<Vec<String>>>()
                .map_err(db_err)?;
        }
        Ok(profiles)
    }

    pub fn delete_profile(&self, id: &str) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute("DELETE FROM profile_mods WHERE profile_id = ?1", [id])?;
            tx.execute("DELETE FROM profiles WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    // ------------------------------------------------------------------ downloads

    pub fn put_download(&self, id: &str, state: &str, json: &str, created_at: i64, finished_at: Option<i64>) -> Result<()> {
        self.conn
            .lock()
            .execute(
                "INSERT INTO downloads(id, state, json, created_at, finished_at) VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(id) DO UPDATE SET state = excluded.state, json = excluded.json, finished_at = excluded.finished_at",
                params![id, state, json, created_at, finished_at],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn list_downloads(&self) -> Result<Vec<String>> {
        let conn = self.conn.lock();
        let mut st = conn.prepare("SELECT json FROM downloads ORDER BY created_at DESC").map_err(db_err)?;
        let rows = st.query_map([], |r| r.get(0)).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<String>>>().map_err(db_err)
    }

    pub fn delete_download(&self, id: &str) -> Result<()> {
        self.conn.lock().execute("DELETE FROM downloads WHERE id = ?1", [id]).map_err(db_err)?;
        Ok(())
    }

    // ------------------------------------------------------------------ http cache

    pub fn cache_get(&self, key: &str) -> Result<Option<(String, Option<String>, i64)>> {
        self.conn
            .lock()
            .query_row("SELECT body, etag, fetched_at FROM http_cache WHERE key = ?1", [key], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()
            .map_err(db_err)
    }

    pub fn cache_put(&self, key: &str, body: &str, etag: Option<&str>) -> Result<()> {
        self.conn
            .lock()
            .execute(
                "INSERT INTO http_cache(key, body, etag, fetched_at) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(key) DO UPDATE SET body = excluded.body, etag = excluded.etag, fetched_at = excluded.fetched_at",
                params![key, body, etag, summ_core::now_unix()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    pub fn cache_touch(&self, key: &str) -> Result<()> {
        self.conn
            .lock()
            .execute("UPDATE http_cache SET fetched_at = ?2 WHERE key = ?1", params![key, summ_core::now_unix()])
            .map_err(db_err)?;
        Ok(())
    }

    pub fn cache_prune(&self, older_than: i64) -> Result<usize> {
        self.conn
            .lock()
            .execute("DELETE FROM http_cache WHERE fetched_at < ?1", [older_than])
            .map_err(db_err)
    }

    // ------------------------------------------------------------------ shadowed files

    fn row_to_shadow(r: &rusqlite::Row<'_>) -> rusqlite::Result<ShadowedFile> {
        Ok(ShadowedFile {
            emulator_id: r.get("emulator_id")?,
            path: r.get("path")?,
            owner_id: r.get("owner_id")?,
            by_owner_id: r.get("by_owner_id")?,
            stash_path: r.get("stash_path")?,
            size: r.get::<_, i64>("size")? as u64,
            sha256: r.get("sha256")?,
        })
    }

    pub fn put_shadow_tx(tx: &rusqlite::Transaction<'_>, f: &ShadowedFile) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT OR REPLACE INTO shadowed_files(emulator_id, path_key, path, owner_id, by_owner_id, stash_path, size, sha256)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![f.emulator_id, path_key(&f.path), f.path, f.owner_id, f.by_owner_id, f.stash_path, f.size as i64, f.sha256],
        )?;
        Ok(())
    }

    pub fn delete_shadow_tx(tx: &rusqlite::Transaction<'_>, emulator_id: &str, path: &str, owner_id: &str) -> rusqlite::Result<()> {
        tx.execute(
            "DELETE FROM shadowed_files WHERE emulator_id = ?1 AND path_key = ?2 AND owner_id = ?3",
            params![emulator_id, path_key(path), owner_id],
        )?;
        Ok(())
    }

    fn shadows_where(&self, column: &str, id: &str) -> Result<Vec<ShadowedFile>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare(&format!("SELECT * FROM shadowed_files WHERE {column} = ?1 ORDER BY path"))
            .map_err(db_err)?;
        let rows = st.query_map([id], Self::row_to_shadow).map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    /// Files of other mods that `mod_id` overwrote.
    pub fn shadows_by(&self, mod_id: &str) -> Result<Vec<ShadowedFile>> {
        self.shadows_where("by_owner_id", mod_id)
    }

    /// Files of `mod_id` that other mods overwrote.
    pub fn shadows_of(&self, mod_id: &str) -> Result<Vec<ShadowedFile>> {
        self.shadows_where("owner_id", mod_id)
    }

    // ------------------------------------------------------------------ journal

    pub fn begin_transaction(&self, txn_id: &str, emulator_id: &str, label: &str) -> Result<()> {
        self.conn
            .lock()
            .execute(
                "INSERT INTO transactions(txn_id, emulator_id, label, state, created_at) VALUES(?1, ?2, ?3, 'open', ?4)",
                params![txn_id, emulator_id, label, summ_core::now_unix()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    /// Records a step before it is performed (write-ahead), so a crash can be undone.
    pub fn journal(&self, txn_id: &str, op: JournalOp, path: &str, backup: Option<&str>) -> Result<i64> {
        let conn = self.conn.lock();
        let seq: i64 = conn
            .query_row("SELECT COALESCE(MAX(seq), 0) + 1 FROM journal WHERE txn_id = ?1", [txn_id], |r| r.get(0))
            .map_err(db_err)?;
        conn.execute(
            "INSERT INTO journal(txn_id, seq, op, path, backup) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![txn_id, seq, op.as_str(), path, backup],
        )
        .map_err(db_err)?;
        Ok(seq)
    }

    pub fn journal_entries(&self, txn_id: &str) -> Result<Vec<JournalEntry>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare("SELECT txn_id, seq, op, path, backup FROM journal WHERE txn_id = ?1 ORDER BY seq")
            .map_err(db_err)?;
        let rows = st
            .query_map([txn_id], |r| {
                Ok(JournalEntry {
                    txn_id: r.get(0)?,
                    seq: r.get(1)?,
                    op: JournalOp::parse(&r.get::<_, String>(2)?),
                    path: r.get(3)?,
                    backup: r.get(4)?,
                })
            })
            .map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }

    /// Marks a transaction finished inside a larger SQLite transaction, so receipts and the
    /// end of the journal commit atomically.
    pub fn finish_transaction_tx(tx: &rusqlite::Transaction<'_>, txn_id: &str, state: &str) -> rusqlite::Result<()> {
        tx.execute("UPDATE transactions SET state = ?2 WHERE txn_id = ?1", params![txn_id, state])?;
        tx.execute("DELETE FROM journal WHERE txn_id = ?1", [txn_id])?;
        Ok(())
    }

    pub fn finish_transaction(&self, txn_id: &str, state: &str) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute("UPDATE transactions SET state = ?2 WHERE txn_id = ?1", params![txn_id, state])?;
            tx.execute("DELETE FROM journal WHERE txn_id = ?1", [txn_id])?;
            Ok(())
        })
    }

    pub fn transaction_state(&self, txn_id: &str) -> Result<Option<String>> {
        self.conn
            .lock()
            .query_row("SELECT state FROM transactions WHERE txn_id = ?1", [txn_id], |r| r.get(0))
            .optional()
            .map_err(db_err)
    }

    pub fn open_transactions(&self) -> Result<Vec<TransactionRecord>> {
        let conn = self.conn.lock();
        let mut st = conn
            .prepare("SELECT txn_id, emulator_id, label, state, created_at FROM transactions WHERE state = 'open' ORDER BY created_at")
            .map_err(db_err)?;
        let rows = st
            .query_map([], |r| {
                Ok(TransactionRecord {
                    txn_id: r.get(0)?,
                    emulator_id: r.get(1)?,
                    label: r.get(2)?,
                    state: r.get(3)?,
                    created_at: r.get(4)?,
                })
            })
            .map_err(db_err)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(db_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_mod(id: &str) -> ModRecord {
        ModRecord {
            id: id.into(),
            emulator_id: "emu".into(),
            name: format!("Mod {id}"),
            kind: ModKind::ArcMod,
            origin: ModOrigin::GameBanana,
            version: Some("1.0".into()),
            enabled: true,
            installed_at: 1,
            updated_at: 1,
            gb_mod_id: Some(42),
            gb_file_id: Some(7),
            gb_file_md5: None,
            gb_date_updated: None,
            latest_version: None,
            update_available: false,
            notes: None,
            priority: 0,
            source_name: None,
        }
    }

    #[test]
    fn mods_and_ownership_roundtrip() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_mod(&sample_mod("a")).unwrap();
        db.with_tx(|tx| {
            Database::put_owned_file_tx(tx, &OwnedFile {
                emulator_id: "emu".into(),
                path: "ultimate/mods/A/x.bin".into(),
                owner_type: OwnerType::Mod,
                owner_id: "a".into(),
                size: 3,
                sha256: "abc".into(),
                stashed: false,
            })
        })
        .unwrap();
        let owner = db.owner_of("emu", "ULTIMATE/mods/a/X.BIN").unwrap().unwrap();
        assert_eq!(owner.owner_id, "a");
        assert_eq!(db.list_mods("emu").unwrap().len(), 1);
        assert_eq!(db.find_mod_by_gb("emu", 42).unwrap().len(), 1);
        db.with_tx(|tx| Database::delete_mod_tx(tx, "a")).unwrap();
        assert!(db.owner_of("emu", "ultimate/mods/A/x.bin").unwrap().is_none());
    }

    #[test]
    fn journal_tracks_open_transactions() {
        let db = Database::open_in_memory().unwrap();
        db.begin_transaction("t1", "emu", "install").unwrap();
        db.journal("t1", JournalOp::Backup, "a", Some(".summ/backups/t1/a")).unwrap();
        db.journal("t1", JournalOp::Create, "a", None).unwrap();
        assert_eq!(db.open_transactions().unwrap().len(), 1);
        let entries = db.journal_entries("t1").unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].seq, 2);
        db.finish_transaction("t1", "committed").unwrap();
        assert!(db.open_transactions().unwrap().is_empty());
    }

    #[test]
    fn profiles_store_members() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_profile(&ProfileRecord {
            id: "p".into(),
            emulator_id: "emu".into(),
            name: "Competitive".into(),
            description: None,
            frameworks_json: "[]".into(),
            plugin_config: None,
            arc_workspace: Some("Competitive".into()),
            created_at: 0,
            updated_at: 0,
            mod_ids: vec!["a".into(), "b".into()],
        })
        .unwrap();
        let p = &db.list_profiles("emu").unwrap()[0];
        assert_eq!(p.mod_ids.len(), 2);
    }
}
