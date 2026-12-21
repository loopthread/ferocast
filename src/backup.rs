//! Database backup validation and staged restore.
//!
//! Uploads are validated before being staged as `ferocast.restore.db`. The file
//! is applied on the next startup, before the storage connection is opened, so
//! we never have to swap a database file out from under a running connection.

use rusqlite::{Connection, OpenFlags};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const PENDING_RESTORE_FILE: &str = "ferocast.restore.db";
/// A database copy made by `ferocast --update` before replacing the binary.
pub const PRE_UPDATE_BACKUP_FILE: &str = "ferocast.db.pre-update";
pub const MAX_BACKUP_BYTES: u64 = 256 * 1024 * 1024;
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";
const REQUIRED_TABLES: &[&str] = &[
    "settings",
    "torrents",
    "viewed",
    "users",
    "sessions",
    "media_items",
    "tmdb_cache",
    "torrent_links",
];

/// Checks the file header, size, integrity, and expected schema before it can
/// replace the live database.
pub fn validate(path: &Path) -> Result<(), String> {
    let mut file = fs::File::open(path).map_err(|e| format!("cannot open backup: {e}"))?;
    let len = file
        .metadata()
        .map_err(|e| format!("cannot stat backup: {e}"))?
        .len();
    if len == 0 {
        return Err("backup is empty".into());
    }
    if len > MAX_BACKUP_BYTES {
        return Err("backup is too large".into());
    }
    let mut header = [0u8; 16];
    file.read_exact(&mut header)
        .map_err(|e| format!("cannot read backup header: {e}"))?;
    if &header != SQLITE_HEADER {
        return Err("not a SQLite database".into());
    }
    drop(file);

    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| format!("cannot open backup database: {e}"))?;
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| format!("cannot check backup integrity: {e}"))?;
    if integrity != "ok" {
        return Err("backup failed its integrity check".into());
    }
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| format!("cannot read backup schema version: {e}"))?;
    if version != crate::storage::SCHEMA_VERSION {
        return Err(format!(
            "backup schema version {version} does not match this build's schema version ({})",
            crate::storage::SCHEMA_VERSION
        ));
    }
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .map_err(|e| format!("cannot read backup schema: {e}"))?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| format!("cannot read backup schema: {e}"))?;
    let mut names = HashSet::new();
    for row in rows {
        names.insert(row.map_err(|e| format!("cannot read backup schema: {e}"))?);
    }
    for table in REQUIRED_TABLES {
        if !names.contains(*table) {
            return Err(format!("backup is missing the {table} table"));
        }
    }
    Ok(())
}

/// Moves an already-validated upload into place for the next startup.
pub fn stage(data_dir: &Path, uploaded: &Path) -> Result<(), String> {
    validate(uploaded)?;
    let pending = data_dir.join(PENDING_RESTORE_FILE);
    fs::rename(uploaded, pending).map_err(|e| format!("cannot stage backup: {e}"))?;
    Ok(())
}

fn swap(data_dir: &Path, pending: &Path) -> Result<(), String> {
    let db = data_dir.join("ferocast.db");
    let new_db = data_dir.join("ferocast.db.restore-new");
    let old_db = data_dir.join("ferocast.db.pre-restore");
    let _ = fs::remove_file(&new_db);

    fs::rename(pending, &new_db).map_err(|e| format!("cannot stage restored database: {e}"))?;
    // WAL/SHM files belong to the database being replaced, not to the backup.
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(data_dir.join(format!("ferocast.db{suffix}")));
    }
    if old_db.exists() {
        fs::remove_file(&old_db).map_err(|e| format!("cannot clear old restore backup: {e}"))?;
    }
    if db.exists() {
        fs::rename(&db, &old_db).map_err(|e| format!("cannot back up current database: {e}"))?;
    }
    if let Err(e) = fs::rename(&new_db, &db) {
        if old_db.exists() {
            let _ = fs::rename(&old_db, &db);
        }
        return Err(format!("cannot install restored database: {e}"));
    }
    let _ = fs::remove_file(&old_db);
    Ok(())
}

/// Removes temporary upload/backup files left by an interrupted request.
/// Returns the number of files removed. The `.invalid.db` restore file is
/// intentionally preserved for inspection.
pub fn cleanup_stale_temp_files(data_dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(data_dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if (name.starts_with(".ferocast-backup-") || name.starts_with(".ferocast-upload-"))
            && fs::remove_file(entry.path()).is_ok()
        {
            removed += 1;
        }
    }
    removed
}

/// Writes a consistent copy of `source` to `destination` using SQLite's
/// backup API. Used before a self-update so an upgrade can be rolled back.
pub fn snapshot_database(source: &Path, destination: &Path) -> Result<(), String> {
    if destination.exists() {
        fs::remove_file(destination).map_err(|e| {
            format!(
                "cannot replace old update backup {}: {e}",
                destination.display()
            )
        })?;
    }
    let src =
        Connection::open(source).map_err(|e| format!("cannot open database for backup: {e}"))?;
    src.backup(rusqlite::DatabaseName::Main, destination, None)
        .map_err(|e| format!("cannot back up database: {e}"))
}

/// Applies a staged restore before the database is opened. An invalid staged
/// file is set aside for inspection instead of preventing startup.
pub fn apply_pending(data_dir: &Path) -> Result<bool, String> {
    let pending = data_dir.join(PENDING_RESTORE_FILE);
    if !pending.exists() {
        return Ok(false);
    }
    if let Err(e) = validate(&pending) {
        let rejected: PathBuf = data_dir.join("ferocast.restore.invalid.db");
        let _ = fs::remove_file(&rejected);
        if let Err(rename_err) = fs::rename(&pending, &rejected) {
            return Err(format!(
                "staged restore is invalid ({e}) and could not be set aside: {rename_err}"
            ));
        }
        tracing::warn!(
            "staged restore was not applied and was set aside as {}: {e}",
            rejected.display()
        );
        return Ok(false);
    }
    swap(data_dir, &pending)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_files_that_are_not_sqlite_databases() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.db");
        fs::write(&bad, b"not a sqlite database file").unwrap();
        assert!(validate(&bad).unwrap_err().contains("not a SQLite"));
    }

    #[test]
    fn snapshots_a_consistent_database_copy() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ferocast.db");
        let copy = dir.path().join(PRE_UPDATE_BACKUP_FILE);
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO settings VALUES ('marker', 'before-update');",
            )
            .unwrap();
        }
        snapshot_database(&db, &copy).unwrap();
        let conn = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let value: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'marker'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(value, "before-update");
    }

    #[test]
    fn removes_stale_upload_files_without_touching_the_invalid_restore_marker() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".ferocast-upload-old.db"), b"x").unwrap();
        fs::write(dir.path().join(".ferocast-backup-old.db"), b"x").unwrap();
        fs::write(dir.path().join("ferocast.restore.invalid.db"), b"x").unwrap();
        fs::write(dir.path().join("keep.txt"), b"x").unwrap();
        assert_eq!(cleanup_stale_temp_files(dir.path()), 2);
        assert!(!dir.path().join(".ferocast-upload-old.db").exists());
        assert!(!dir.path().join(".ferocast-backup-old.db").exists());
        assert!(dir.path().join("ferocast.restore.invalid.db").exists());
        assert!(dir.path().join("keep.txt").exists());
    }

    #[test]
    fn applies_a_staged_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ferocast.db");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 CREATE TABLE torrents (hash TEXT PRIMARY KEY);
                 CREATE TABLE viewed (hash TEXT, file_index INTEGER);
                 CREATE TABLE users (username TEXT PRIMARY KEY, password TEXT, role TEXT);
                 CREATE TABLE sessions (token TEXT PRIMARY KEY, username TEXT);
                 CREATE TABLE media_items (id TEXT PRIMARY KEY);
                 CREATE TABLE tmdb_cache (key TEXT PRIMARY KEY);
                 CREATE TABLE torrent_links (id TEXT PRIMARY KEY);
                 INSERT INTO settings VALUES ('marker', 'restored');",
            )
            .unwrap();
            conn.pragma_update(None, "user_version", crate::storage::SCHEMA_VERSION)
                .unwrap();
        }
        let pending = dir.path().join(PENDING_RESTORE_FILE);
        fs::copy(&db, &pending).unwrap();
        assert!(apply_pending(dir.path()).unwrap());
        assert!(db.exists());
        assert!(!pending.exists());
        let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let value: String = conn
            .query_row("SELECT value FROM settings WHERE key = 'marker'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(value, "restored");
    }

    fn write_minimal_backup(path: &Path, schema_version: i64) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE torrents (hash TEXT PRIMARY KEY);
             CREATE TABLE viewed (hash TEXT, file_index INTEGER);
             CREATE TABLE users (username TEXT PRIMARY KEY, password TEXT, role TEXT);
             CREATE TABLE sessions (token TEXT PRIMARY KEY, username TEXT);
             CREATE TABLE media_items (id TEXT PRIMARY KEY);
             CREATE TABLE tmdb_cache (key TEXT PRIMARY KEY);
             CREATE TABLE torrent_links (id TEXT PRIMARY KEY);",
        )
        .unwrap();
        conn.pragma_update(None, "user_version", schema_version)
            .unwrap();
    }

    #[test]
    fn rejects_backups_from_incompatible_schema_versions() {
        let dir = tempfile::tempdir().unwrap();
        let current = crate::storage::SCHEMA_VERSION;
        let current_path = dir.path().join("current.db");
        write_minimal_backup(&current_path, current);
        assert!(validate(&current_path).is_ok());

        for version in [current - 1, current + 1] {
            let path = dir.path().join(format!("v{version}.db"));
            write_minimal_backup(&path, version);
            let err = validate(&path).unwrap_err();
            assert!(err.contains("schema version"), "{err}");
        }
    }

    #[test]
    fn sets_aside_an_invalid_staged_restore_and_keeps_starting() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ferocast.db");
        fs::write(&db, b"existing database marker").unwrap();
        let pending = dir.path().join(PENDING_RESTORE_FILE);
        fs::write(&pending, b"not a sqlite database").unwrap();

        assert!(!apply_pending(dir.path()).unwrap());
        assert!(!pending.exists());
        assert!(dir.path().join("ferocast.restore.invalid.db").exists());
        assert_eq!(fs::read(&db).unwrap(), b"existing database marker");
    }
}
