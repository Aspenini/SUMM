use rusqlite::Connection;
use summ_core::{Result, SummError};

/// Ordered migrations; `PRAGMA user_version` records how many have been applied.
const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE kv (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE emulators (
    id TEXT PRIMARY KEY,
    json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE mods (
    id TEXT PRIMARY KEY,
    emulator_id TEXT NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL,
    origin TEXT NOT NULL,
    version TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    installed_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    gb_mod_id INTEGER,
    gb_file_id INTEGER,
    gb_file_md5 TEXT,
    gb_date_updated INTEGER,
    latest_version TEXT,
    update_available INTEGER NOT NULL DEFAULT 0,
    notes TEXT,
    priority INTEGER NOT NULL DEFAULT 0,
    source_name TEXT
);
CREATE INDEX mods_emulator ON mods(emulator_id);
CREATE INDEX mods_gb ON mods(emulator_id, gb_mod_id);

CREATE TABLE owned_files (
    emulator_id TEXT NOT NULL,
    path_key TEXT NOT NULL,
    path TEXT NOT NULL,
    owner_type TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    size INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    stashed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (emulator_id, path_key)
);
CREATE INDEX owned_files_owner ON owned_files(owner_type, owner_id);

CREATE TABLE frameworks (
    emulator_id TEXT NOT NULL,
    framework_id TEXT NOT NULL,
    version TEXT NOT NULL,
    installed_at INTEGER NOT NULL,
    asset_sha256 TEXT,
    PRIMARY KEY (emulator_id, framework_id)
);

CREATE TABLE relations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    mod_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    target_name TEXT NOT NULL,
    target_url TEXT,
    target_mod_id TEXT,
    target_framework TEXT,
    source TEXT NOT NULL,
    detail TEXT
);
CREATE INDEX relations_mod ON relations(mod_id);

CREATE TABLE profiles (
    id TEXT PRIMARY KEY,
    emulator_id TEXT NOT NULL,
    name TEXT NOT NULL,
    description TEXT,
    frameworks_json TEXT NOT NULL DEFAULT '[]',
    plugin_config TEXT,
    arc_workspace TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE profile_mods (
    profile_id TEXT NOT NULL,
    mod_id TEXT NOT NULL,
    PRIMARY KEY (profile_id, mod_id)
);

CREATE TABLE downloads (
    id TEXT PRIMARY KEY,
    state TEXT NOT NULL,
    json TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    finished_at INTEGER
);

CREATE TABLE http_cache (
    key TEXT PRIMARY KEY,
    body TEXT NOT NULL,
    etag TEXT,
    fetched_at INTEGER NOT NULL
);

CREATE TABLE transactions (
    txn_id TEXT PRIMARY KEY,
    emulator_id TEXT NOT NULL,
    label TEXT NOT NULL,
    state TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

CREATE TABLE journal (
    txn_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    op TEXT NOT NULL,
    path TEXT NOT NULL,
    backup TEXT,
    PRIMARY KEY (txn_id, seq)
);
"#, r#"
CREATE TABLE shadowed_files (
    emulator_id TEXT NOT NULL,
    path_key TEXT NOT NULL,
    path TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    by_owner_id TEXT NOT NULL,
    stash_path TEXT NOT NULL,
    size INTEGER NOT NULL,
    sha256 TEXT NOT NULL,
    PRIMARY KEY (emulator_id, path_key, owner_id)
);
CREATE INDEX shadowed_by ON shadowed_files(by_owner_id);
CREATE INDEX shadowed_owner ON shadowed_files(owner_id);
"#];

pub fn migrate(conn: &Connection) -> Result<()> {
    let applied: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| SummError::Database(e.to_string()))?;
    if applied as usize > MIGRATIONS.len() {
        return Err(SummError::Database(format!(
            "database schema version {applied} is newer than this SUMM build supports ({})",
            MIGRATIONS.len()
        )));
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(applied as usize) {
        conn.execute_batch(&format!("BEGIN; {sql}; PRAGMA user_version = {}; COMMIT;", i + 1))
            .map_err(|e| SummError::Database(format!("migration {} failed: {e}", i + 1)))?;
    }
    Ok(())
}
