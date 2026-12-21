use rusqlite::{Connection, params, params_from_iter};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

#[derive(Debug, Clone)]
pub struct SavedMedia {
    pub id: String,
    pub user_id: String,
    pub tmdb_id: i64,
    pub media_type: String,
    pub title: String,
    pub overview: String,
    pub poster: String,
    pub backdrop: String,
    pub year: String,
    pub rating: f64,
    pub tags: String,
    /// Unix timestamp when the item was added to the library.
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct SavedTorrent {
    pub hash: String,
    pub link: String,
    pub title: String,
    pub category: String,
    pub poster: String,
    pub data: String,
    /// Folder holding the torrent's data on disk. Empty when the torrent is kept in memory.
    pub cache_dir: String,
    pub owner: Option<String>,
    /// Whether this torrent may contact embedded trackers. False for untrusted
    /// user additions and legacy rows unless an administrator already owned them.
    pub allow_trackers: bool,
    /// Unix timestamp when the torrent was first added. 0 for legacy rows.
    pub saved_at: i64,
}

/// Torrent hashes affected by deleting a user. `removed` torrents were deleted;
/// `detached` torrents remain and are now unowned.
#[derive(Debug, Default)]
pub struct UserDeletion {
    pub removed_torrents: Vec<String>,
    pub detached_torrents: Vec<String>,
}

fn query_hashes(
    conn: &rusqlite::Connection,
    sql: &str,
    username: &str,
) -> Result<Vec<String>, String> {
    let mut stmt = conn.prepare(sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![username], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// Current database schema version: the frozen 0.1.0 baseline. Fresh
/// databases are created at this version (see `init_schema`). Bump it only
/// together with an ordered migration step in `migrate_schema` that
/// upgrades the previous version; versions with no step are refused.
pub const SCHEMA_VERSION: i64 = 2;

/// Reads a setting without creating, migrating, or locking the database for
/// writes. The updater uses this so `--update-check` can honor proxy settings
/// while the main server is running.
pub fn read_saved_setting(path: &std::path::Path, key: &str) -> Option<String> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .ok()
}

pub struct Storage {
    data_dir: PathBuf,
    conn: Arc<Mutex<Connection>>,
    // The connection is serialized, so only one operation should enter Tokio's
    // blocking pool at a time. Other callers wait asynchronously instead of
    // occupying blocking threads while the connection is busy.
    operation_slots: Arc<Semaphore>,
}

/// Whether any ferocast table already exists. Distinguishes a fresh
/// database (created by `init_schema`, then stamped at `SCHEMA_VERSION`)
/// from one left by an older build, whose version must be checked before
/// any schema is created.
fn has_ferocast_tables(conn: &Connection) -> Result<bool, String> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN \
             ('settings', 'torrents', 'viewed', 'users', 'sessions', \
              'media_items', 'tmdb_cache', 'torrent_links')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| format!("cannot inspect database tables: {e}"))?;
    Ok(count > 0)
}

/// The version of an existing database, or `None` for a fresh one (no
/// ferocast tables and version 0). A database with a non-zero version but
/// no tables still counts as existing, so it is refused by
/// `migrate_schema` instead of being silently re-stamped as fresh.
fn existing_database_version(conn: &Connection) -> Result<Option<i64>, String> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("cannot read database schema version: {e}"))?;
    if version != 0 || has_ferocast_tables(conn)? {
        Ok(Some(version))
    } else {
        Ok(None)
    }
}

/// Upgrades an existing database to `SCHEMA_VERSION`.
///
/// 0.1.0 shipped no upgrade path: databases older than the baseline are
/// refused (they come from pre-release unstable builds) and newer ones are
/// refused rather than downgraded. When the schema next changes, bump
/// `SCHEMA_VERSION` and add one ordered step per version here, e.g.
/// `migrate_v2_to_v3(conn)?` applying only that change.
fn migrate_schema(conn: &mut Connection) -> Result<(), String> {
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|e| format!("cannot read database schema version: {e}"))?;
    if version > SCHEMA_VERSION {
        return Err(format!(
            "database schema version {version} is newer than this build supports ({SCHEMA_VERSION}); \
             upgrade ferocast instead of downgrading it"
        ));
    }
    if version < SCHEMA_VERSION {
        return Err(format!(
            "database schema version {version} predates this build's schema ({SCHEMA_VERSION}); \
             databases from pre-0.1.0 unstable builds are not upgraded automatically - \
             back up anything you need and start ferocast with a fresh data directory"
        ));
    }
    Ok(())
}

impl Storage {
    pub async fn new(path: &std::path::Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        // Performance and concurrency tweaks: WAL lets readers proceed while a
        // write is in flight, NORMAL sync is safe enough for this workload, and
        // a busy timeout avoids spurious "database is locked" errors. These are
        // best-effort: a filesystem that cannot enable WAL (for example some
        // network mounts) should not prevent the server from starting. Schema
        // migrations remain fatal below.
        for (pragma, value) in [
            ("journal_mode", "WAL"),
            ("synchronous", "NORMAL"),
            ("temp_store", "MEMORY"),
        ] {
            if let Err(e) = conn.pragma_update(None, pragma, value) {
                tracing::warn!("could not set SQLite {pragma}: {e}");
            }
        }
        if let Err(e) = conn.pragma_update(None, "busy_timeout", 5000i64) {
            tracing::warn!("could not set SQLite busy timeout: {e}");
        }
        if let Err(e) = conn.pragma_update(None, "cache_size", -8000i64) {
            tracing::warn!("could not configure SQLite cache size: {e}");
        }
        let data_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let s = Self {
            data_dir,
            conn: Arc::new(Mutex::new(conn)),
            operation_slots: Arc::new(Semaphore::new(1)),
        };
        s.initialize().await?;
        Ok(s)
    }

    /// Runs one SQLite operation on the blocking pool so the async runtime's
    /// worker threads never wait on disk I/O. Operations still run one at a time
    /// on the single connection.
    async fn run<T, F>(&self, f: F) -> T
    where
        F: FnOnce(&mut Connection) -> T + Send + 'static,
        T: Send + 'static,
    {
        // Wait asynchronously for the single connection slot before spawning.
        // Otherwise a burst of requests can fill Tokio's shared blocking pool
        // with tasks that are only waiting for the SQLite mutex.
        let permit = self
            .operation_slots
            .clone()
            .acquire_owned()
            .await
            .expect("sqlite operation semaphore is never closed");
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let mut guard = conn.lock().unwrap_or_else(|p| p.into_inner());
            f(&mut guard)
        })
        .await
        .unwrap_or_else(|e| match e.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(e) => panic!("sqlite task was cancelled: {e}"),
        })
    }

    async fn init_schema(&self) -> Result<(), String> {
        self.run(|conn| {
            conn.execute_batch(
                r#"
            CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS torrents (
                hash TEXT PRIMARY KEY,
                link TEXT NOT NULL,
                title TEXT NOT NULL DEFAULT '',
                category TEXT NOT NULL DEFAULT '',
                poster TEXT NOT NULL DEFAULT '',
                data TEXT NOT NULL DEFAULT '',
                saved_at INTEGER NOT NULL DEFAULT 0,
                refcount INTEGER NOT NULL DEFAULT 0,
                cache_dir TEXT NOT NULL DEFAULT '',
                pinned INTEGER NOT NULL DEFAULT 0,
                owner TEXT,
                allow_trackers INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS viewed (
                user_id TEXT NOT NULL,
                hash TEXT NOT NULL,
                file_index INTEGER NOT NULL,
                time_code REAL NOT NULL,
                duration REAL NOT NULL DEFAULT 0,
                watched INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(user_id, hash, file_index)
            );
            CREATE TABLE IF NOT EXISTS users (
                username TEXT PRIMARY KEY,
                password TEXT NOT NULL,
                role TEXT NOT NULL DEFAULT 'user'
            );
            CREATE TABLE IF NOT EXISTS sessions (
                token TEXT PRIMARY KEY,
                username TEXT NOT NULL,
                created_at INTEGER NOT NULL DEFAULT 0,
                expires_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS media_items (
                id TEXT PRIMARY KEY,
                user_id TEXT NOT NULL,
                tmdb_id INTEGER NOT NULL,
                media_type TEXT NOT NULL,
                title TEXT NOT NULL,
                overview TEXT NOT NULL DEFAULT '',
                poster TEXT NOT NULL DEFAULT '',
                backdrop TEXT NOT NULL DEFAULT '',
                year TEXT NOT NULL DEFAULT '',
                rating REAL NOT NULL DEFAULT 0,
                tags TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL DEFAULT 0,
                UNIQUE(user_id, tmdb_id, media_type)
            );
            CREATE TABLE IF NOT EXISTS tmdb_cache (
                key TEXT PRIMARY KEY,
                body TEXT NOT NULL,
                fetched_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS torrent_links (
                id TEXT PRIMARY KEY,
                user_id TEXT NOT NULL,
                media_id TEXT NOT NULL,
                torrent_hash TEXT NOT NULL,
                created_at INTEGER NOT NULL DEFAULT 0,
                UNIQUE(user_id, media_id, torrent_hash)
            );
            CREATE INDEX IF NOT EXISTS idx_torrent_links_user ON torrent_links(user_id);
            CREATE INDEX IF NOT EXISTS idx_torrent_links_hash ON torrent_links(torrent_hash);
            CREATE INDEX IF NOT EXISTS idx_torrent_links_media ON torrent_links(media_id);
            CREATE INDEX IF NOT EXISTS idx_viewed_hash ON viewed(hash);
            CREATE INDEX IF NOT EXISTS idx_sessions_user ON sessions(username);
            CREATE INDEX IF NOT EXISTS idx_sessions_expires ON sessions(expires_at);
            CREATE INDEX IF NOT EXISTS idx_media_user ON media_items(user_id);
            CREATE INDEX IF NOT EXISTS idx_tmdb_cache_fetched ON tmdb_cache(fetched_at);
            "#,
            )
            .map_err(|e| format!("cannot create SQLite schema: {e}"))
        })
        .await
    }

    /// Applies schema upgrades in order. Unlike the old best-effort block, an
    /// unexpected SQL error aborts startup instead of leaving a half-migrated
    /// database running.
    async fn migrate(&self) -> Result<(), String> {
        self.run(migrate_schema).await
    }

    /// Brings the database to `SCHEMA_VERSION`: a fresh database gets the
    /// baseline schema and is stamped with its version; an existing one is
    /// checked (and upgraded, once upgrade steps exist) before any schema
    /// is created, so a refused database is left untouched instead of
    /// failing partway through `init_schema`.
    async fn initialize(&self) -> Result<(), String> {
        let existing = self.run(|conn| existing_database_version(conn)).await?;
        if existing.is_none() {
            self.init_schema().await?;
            return self
                .run(|conn| {
                    conn.pragma_update(None, "user_version", SCHEMA_VERSION)
                        .map_err(|e| format!("cannot record database schema version: {e}"))
                })
                .await;
        }
        self.migrate().await?;
        self.init_schema().await
    }

    /// Directory holding the database; used for temporary files that should
    /// stay under the configured data root.
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Cheap database liveness check used by `/ready`.
    pub async fn ping(&self) -> Result<(), String> {
        self.run(|conn| {
            conn.query_row("SELECT 1", [], |row| row.get::<_, i64>(0))
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn get_setting(&self, key: &str) -> Option<String> {
        let key = key.to_owned();
        self.run(move |conn| {
            conn.query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .ok()
        })
        .await
    }

    pub async fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let key = key.to_owned();
        let value = value.to_owned();
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn list_torrents(&self) -> Result<Vec<SavedTorrent>, String> {
        self.run(|conn| {
            let mut stmt = conn
                .prepare("SELECT hash,link,title,category,poster,data,cache_dir,owner,allow_trackers,saved_at FROM torrents")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(SavedTorrent {
                        hash: r.get(0)?,
                        link: r.get(1)?,
                        title: r.get(2)?,
                        category: r.get(3)?,
                        poster: r.get(4)?,
                        data: r.get(5)?,
                        cache_dir: r.get(6)?,
                        owner: r.get(7).ok(),
                        allow_trackers: r.get::<_, i64>(8).unwrap_or(0) != 0,
                        saved_at: r.get(9).unwrap_or(0),
                    })
                })
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn get_torrent(&self, hash: &str) -> Option<SavedTorrent> {
        let hash = hash.to_owned();
        self.run(move |conn| {
            let mut stmt = conn
                .prepare("SELECT hash,link,title,category,poster,data,cache_dir,owner,allow_trackers,saved_at FROM torrents WHERE hash = ?1")
                .ok()?;
            stmt.query_row(params![hash], |r| {
                Ok(SavedTorrent {
                    hash: r.get(0)?,
                    link: r.get(1)?,
                    title: r.get(2)?,
                    category: r.get(3)?,
                    poster: r.get(4)?,
                    data: r.get(5)?,
                    cache_dir: r.get(6)?,
                    owner: r.get(7).ok(),
                    allow_trackers: r.get::<_, i64>(8).unwrap_or(0) != 0,
                    saved_at: r.get(9).unwrap_or(0),
                })
            })
            .ok()
        })
        .await
    }

    pub async fn save_torrent(&self, hash: &str, t: &SavedTorrent) -> Result<(), String> {
        let hash = hash.to_owned();
        let t = t.clone();
        // Keep the original add time across metadata and owner updates.
        let saved_at = if t.saved_at > 0 {
            t.saved_at
        } else {
            chrono_now()
        };
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO torrents(hash,link,title,category,poster,data,saved_at,cache_dir,owner,allow_trackers) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(hash) DO UPDATE SET link=excluded.link,title=excluded.title,category=excluded.category,poster=excluded.poster,data=excluded.data,saved_at=excluded.saved_at,cache_dir=excluded.cache_dir,owner=excluded.owner,allow_trackers=excluded.allow_trackers",
                params![hash, t.link, t.title, t.category, t.poster, t.data, saved_at, t.cache_dir, t.owner, t.allow_trackers],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn delete_torrent(&self, hash: &str) -> Result<(), String> {
        let hash = hash.to_owned();
        self.run(move |conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM viewed WHERE hash = ?1", params![hash])
                .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM torrents WHERE hash = ?1", params![hash])
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn list_viewed(&self, user_id: &str, hash: &str) -> Vec<(usize, f64, f64, bool)> {
        let user_id = user_id.to_owned();
        let hash = hash.to_owned();
        self.run(move |conn| {
            let mut stmt = match conn.prepare(
                "SELECT file_index,time_code,duration,watched FROM viewed WHERE user_id = ?1 AND hash = ?2",
            ) {
                Ok(s) => s,
                Err(_) => return vec![],
            };
            let rows = stmt
                .query_map(params![user_id, hash], |r| {
                    Ok((
                        r.get::<_, i64>(0)? as usize,
                        r.get(1)?,
                        r.get(2)?,
                        r.get::<_, i64>(3)? != 0,
                    ))
                })
                .ok();
            match rows {
                Some(r) => r.filter_map(|x| x.ok()).collect(),
                None => vec![],
            }
        })
        .await
    }

    /// Viewed entries for several torrents in one query.
    pub async fn list_viewed_many(
        &self,
        user_id: &str,
        hashes: &[String],
    ) -> Vec<(String, usize, f64, f64, bool)> {
        let user_id = user_id.to_owned();
        let hashes = hashes.to_vec();
        self.run(move |conn| {
            // Stay below SQLite's bound-variable limit for large libraries.
            const MAX_VARS: usize = 500;
            let mut out = Vec::new();
            for chunk in hashes.chunks(MAX_VARS) {
                let placeholders = std::iter::repeat_n("?", chunk.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT hash, file_index, time_code, duration, watched FROM viewed \
                     WHERE user_id = ? AND hash IN ({placeholders})"
                );
                let mut values: Vec<rusqlite::types::Value> = Vec::with_capacity(chunk.len() + 1);
                values.push(user_id.clone().into());
                values.extend(chunk.iter().cloned().map(Into::into));
                let mut stmt = match conn.prepare(&sql) {
                    Ok(stmt) => stmt,
                    Err(_) => return out,
                };
                let rows = stmt
                    .query_map(params_from_iter(values.iter()), |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)? as usize,
                            row.get(2)?,
                            row.get(3)?,
                            row.get::<_, i64>(4)? != 0,
                        ))
                    })
                    .ok();
                if let Some(rows) = rows {
                    out.extend(rows.filter_map(|row| row.ok()));
                }
            }
            out
        })
        .await
    }

    /// Every viewed entry for torrents linked into a user's library, in one
    /// query. Continue-watching used to issue one lookup per torrent.
    pub async fn list_viewed_for_user(
        &self,
        user_id: &str,
    ) -> Vec<(String, usize, f64, f64, bool)> {
        let user_id = user_id.to_owned();
        self.run(move |conn| {
            let mut stmt = match conn.prepare(
                "SELECT DISTINCT viewed.hash, viewed.file_index, viewed.time_code, \
                        viewed.duration, viewed.watched \
                 FROM viewed JOIN torrent_links ON torrent_links.torrent_hash = viewed.hash \
                 WHERE torrent_links.user_id = ?1 AND viewed.user_id = ?1",
            ) {
                Ok(stmt) => stmt,
                Err(_) => return vec![],
            };
            let rows = stmt
                .query_map(params![user_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)? as usize,
                        row.get(2)?,
                        row.get(3)?,
                        row.get::<_, i64>(4)? != 0,
                    ))
                })
                .ok();
            match rows {
                Some(rows) => rows.filter_map(|row| row.ok()).collect(),
                None => vec![],
            }
        })
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn mark_viewed(
        &self,
        user_id: &str,
        hash: &str,
        file_index: usize,
        time_code: f64,
        duration: f64,
        watched: bool,
    ) -> Result<(), String> {
        let user_id = user_id.to_owned();
        let hash = hash.to_owned();
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO viewed(user_id,hash,file_index,time_code,duration,watched) \
                 VALUES(?1,?2,?3,?4,?5,?6) \
                 ON CONFLICT(user_id,hash,file_index) DO UPDATE SET \
                 time_code=excluded.time_code,duration=excluded.duration,watched=excluded.watched",
                params![
                    user_id,
                    hash,
                    file_index as i64,
                    time_code,
                    duration,
                    if watched { 1 } else { 0 }
                ],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn delete_viewed(
        &self,
        user_id: &str,
        hash: &str,
        file_index: usize,
    ) -> Result<(), String> {
        let user_id = user_id.to_owned();
        let hash = hash.to_owned();
        self.run(move |conn| {
            conn.execute(
                "DELETE FROM viewed WHERE user_id = ?1 AND hash = ?2 AND file_index = ?3",
                params![user_id, hash, file_index as i64],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    /// Removes a user, their sessions, library and links. Torrents they owned are
    /// deleted when nothing links them any more; otherwise they are kept and
    /// become unowned so other users' links keep working.
    pub async fn delete_user(&self, username: &str) -> Result<UserDeletion, String> {
        let username = username.to_owned();
        self.run(move |conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let linked = query_hashes(
                &tx,
                "SELECT DISTINCT torrent_hash FROM torrent_links WHERE user_id = ?1",
                &username,
            )?;
            let owned = query_hashes(&tx, "SELECT hash FROM torrents WHERE owner = ?1", &username)?;
            tx.execute(
                "DELETE FROM sessions WHERE username = ?1",
                params![username],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM torrent_links WHERE user_id = ?1",
                params![username],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM media_items WHERE user_id = ?1",
                params![username],
            )
            .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM viewed WHERE user_id = ?1", params![username])
                .map_err(|e| e.to_string())?;
            // Refcount counts link rows, so recompute it for every affected torrent.
            for hash in linked.iter().chain(owned.iter()) {
                tx.execute(
                    "UPDATE torrents SET refcount = (SELECT COUNT(*) FROM torrent_links WHERE torrent_hash = ?1) WHERE hash = ?1",
                    params![hash],
                )
                .map_err(|e| e.to_string())?;
            }
            let mut deletion = UserDeletion::default();
            for hash in owned {
                let refcount: i64 = tx
                    .query_row(
                        "SELECT refcount FROM torrents WHERE hash = ?1",
                        params![hash],
                        |r| r.get(0),
                    )
                    .map_err(|e| e.to_string())?;
                if refcount > 0 {
                    tx.execute(
                        "UPDATE torrents SET owner = NULL WHERE hash = ?1",
                        params![hash],
                    )
                    .map_err(|e| e.to_string())?;
                    deletion.detached_torrents.push(hash);
                } else {
                    tx.execute("DELETE FROM viewed WHERE hash = ?1", params![hash])
                        .map_err(|e| e.to_string())?;
                    tx.execute("DELETE FROM torrents WHERE hash = ?1", params![hash])
                        .map_err(|e| e.to_string())?;
                    deletion.removed_torrents.push(hash);
                }
            }
            tx.execute("DELETE FROM users WHERE username = ?1", params![username])
                .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(deletion)
        })
        .await
    }

    pub async fn create_media(&self, m: &SavedMedia) -> Result<SavedMedia, String> {
        let mut m = m.clone();
        let created_at = chrono_now();
        m.created_at = created_at;
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO media_items(id,user_id,tmdb_id,media_type,title,overview,poster,backdrop,year,rating,tags,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
                params![m.id, m.user_id, m.tmdb_id, m.media_type, m.title, m.overview, m.poster, m.backdrop, m.year, m.rating, m.tags, created_at],
            ).map_err(|e| e.to_string())?;
            Ok(m)
        })
        .await
    }

    /// Removes legacy "local" accounts, sessions, library items, and links.
    /// Shared torrents are detached instead of deleted. Returns the number of
    /// media items removed.
    pub async fn delete_legacy_local_library(&self) -> Result<usize, String> {
        self.run(|conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM sessions WHERE lower(trim(username)) = 'local'",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM viewed WHERE lower(trim(user_id)) = 'local'",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM torrent_links WHERE lower(trim(user_id)) = 'local'",
                [],
            )
            .map_err(|e| e.to_string())?;
            let removed = tx
                .execute(
                    "DELETE FROM media_items WHERE lower(trim(user_id)) = 'local'",
                    [],
                )
                .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE torrents SET refcount = (SELECT COUNT(*) FROM torrent_links l WHERE l.torrent_hash = torrents.hash)",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE torrents SET allow_trackers = 0 WHERE lower(trim(owner)) = 'local'",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "UPDATE torrents SET owner = NULL WHERE lower(trim(owner)) = 'local' AND refcount > 0",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM viewed WHERE hash IN (SELECT hash FROM torrents WHERE lower(trim(owner)) = 'local' AND refcount = 0)",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM torrents WHERE lower(trim(owner)) = 'local'",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM users WHERE lower(trim(username)) = 'local'",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(removed)
        })
        .await
    }

    pub async fn list_media(&self, user_id: &str) -> Vec<SavedMedia> {
        let user_id = user_id.to_owned();
        self.run(move |conn| {
            let mut stmt = match conn.prepare("SELECT id,user_id,tmdb_id,media_type,title,overview,poster,backdrop,year,rating,tags,created_at FROM media_items WHERE user_id = ?1 ORDER BY created_at DESC, rowid DESC") {
                Ok(s) => s, Err(_) => return vec![],
            };
            let rows = stmt
                .query_map(params![user_id], |r| {
                    Ok(SavedMedia {
                        id: r.get(0)?,
                        user_id: r.get(1)?,
                        tmdb_id: r.get(2)?,
                        media_type: r.get(3)?,
                        title: r.get(4)?,
                        overview: r.get(5)?,
                        poster: r.get(6)?,
                        backdrop: r.get(7)?,
                        year: r.get(8)?,
                        rating: r.get(9)?,
                        tags: r.get(10)?,
                        created_at: r.get(11)?,
                    })
                })
                .ok();
            match rows {
                Some(r) => r.filter_map(|x| x.ok()).collect(),
                None => vec![],
            }
        })
        .await
    }

    /// Returns one page of a user's library, filtering and sorting in SQLite
    /// instead of loading every row and filtering in memory. Tag filtering is
    /// left to the caller because tags are stored as a comma-separated string.
    pub async fn list_media_page(
        &self,
        user_id: &str,
        search: Option<&str>,
        sort: Option<&str>,
        limit: Option<usize>,
        offset: usize,
    ) -> Vec<SavedMedia> {
        const MAX_PAGE_SIZE: usize = 10_000;
        let user_id = user_id.to_owned();
        let search = search.map(str::to_lowercase);
        let sort = sort.map(str::to_owned);
        self.run(move |conn| {
            let mut sql = String::from(
                "SELECT id,user_id,tmdb_id,media_type,title,overview,poster,backdrop,year,rating,tags,created_at \
                 FROM media_items WHERE user_id = ?",
            );
            let mut values: Vec<rusqlite::types::Value> = vec![user_id.into()];
            if let Some(search) = search {
                sql.push_str(" AND instr(lower(title), ?) > 0");
                values.push(search.into());
            }
            match sort.as_deref() {
                Some("title") => sql.push_str(" ORDER BY title"),
                Some("rating") => sql.push_str(" ORDER BY rating DESC"),
                _ => sql.push_str(" ORDER BY created_at DESC, rowid DESC"),
            }
            sql.push_str(" LIMIT ? OFFSET ?");
            let limit = limit
                .map(|value| i64::try_from(value.min(MAX_PAGE_SIZE)).unwrap_or(i64::MAX))
                .unwrap_or(-1);
            values.push(limit.into());
            values.push(i64::try_from(offset).unwrap_or(i64::MAX).into());

            let mut stmt = match conn.prepare(&sql) {
                Ok(stmt) => stmt,
                Err(_) => return vec![],
            };
            let rows = stmt
                .query_map(params_from_iter(values.iter()), |r| {
                    Ok(SavedMedia {
                        id: r.get(0)?,
                        user_id: r.get(1)?,
                        tmdb_id: r.get(2)?,
                        media_type: r.get(3)?,
                        title: r.get(4)?,
                        overview: r.get(5)?,
                        poster: r.get(6)?,
                        backdrop: r.get(7)?,
                        year: r.get(8)?,
                        rating: r.get(9)?,
                        tags: r.get(10)?,
                        created_at: r.get(11)?,
                    })
                })
                .ok();
            match rows {
                Some(rows) => rows.filter_map(|row| row.ok()).collect(),
                None => vec![],
            }
        })
        .await
    }

    pub async fn get_media(&self, id: &str) -> Option<SavedMedia> {
        let id = id.to_owned();
        self.run(move |conn| {
            conn.query_row(
                "SELECT id,user_id,tmdb_id,media_type,title,overview,poster,backdrop,year,rating,tags,created_at FROM media_items WHERE id = ?1",
                params![id],
                |r| Ok(SavedMedia {
                    id: r.get(0)?,
                    user_id: r.get(1)?,
                    tmdb_id: r.get(2)?,
                    media_type: r.get(3)?,
                    title: r.get(4)?,
                    overview: r.get(5)?,
                    poster: r.get(6)?,
                    backdrop: r.get(7)?,
                    year: r.get(8)?,
                    rating: r.get(9)?,
                    tags: r.get(10)?,
                    created_at: r.get(11)?,
                }),
            )
            .ok()
        })
        .await
    }

    pub async fn delete_media(&self, id: &str) -> Result<Vec<String>, String> {
        let id = id.to_owned();
        self.run(move |conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let mut stmt = tx
                .prepare("SELECT DISTINCT torrent_hash FROM torrent_links WHERE media_id = ?1")
                .map_err(|e| e.to_string())?;
            let linked = stmt
                .query_map(params![id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            drop(stmt);
            tx.execute("DELETE FROM torrent_links WHERE media_id = ?1", params![id])
                .map_err(|e| e.to_string())?;
            tx.execute("DELETE FROM media_items WHERE id = ?1", params![id])
                .map_err(|e| e.to_string())?;
            for hash in &linked {
                tx.execute(
                    "UPDATE torrents SET refcount = (SELECT COUNT(*) FROM torrent_links WHERE torrent_hash = ?1) WHERE hash = ?1",
                    params![hash],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
            Ok(linked)
        })
        .await
    }

    pub async fn link_torrent(
        &self,
        user_id: &str,
        media_id: &str,
        torrent_hash: &str,
    ) -> Result<(), String> {
        let user_id = user_id.to_owned();
        let media_id = media_id.to_owned();
        let torrent_hash = torrent_hash.to_owned();
        self.run(move |conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let id = format!("{}-{}-{}", user_id, media_id, torrent_hash);
            tx.execute(
                "INSERT OR IGNORE INTO torrent_links(id,user_id,media_id,torrent_hash,created_at) VALUES(?1,?2,?3,?4,?5)",
                params![id, user_id, media_id, torrent_hash, chrono_now()],
            )
            .map_err(|e| e.to_string())?;
            if tx.changes() > 0 {
                tx.execute(
                    "UPDATE torrents SET refcount = (SELECT COUNT(*) FROM torrent_links WHERE torrent_hash = ?1) WHERE hash = ?1",
                    params![torrent_hash],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())
        })
        .await
    }

    /// Removes one link and returns whether it existed. Refcounts are recomputed
    /// from link rows, so no-op unlinks can never corrupt another user's data.
    pub async fn unlink_torrent(
        &self,
        user_id: &str,
        media_id: &str,
        torrent_hash: &str,
    ) -> Result<bool, String> {
        let user_id = user_id.to_owned();
        let media_id = media_id.to_owned();
        let torrent_hash = torrent_hash.to_owned();
        self.run(move |conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            let removed = tx
                .execute(
                    "DELETE FROM torrent_links WHERE user_id = ?1 AND media_id = ?2 AND torrent_hash = ?3",
                    params![user_id, media_id, torrent_hash],
                )
                .map_err(|e| e.to_string())?
                > 0;
            if removed {
                tx.execute(
                    "UPDATE torrents SET refcount = (SELECT COUNT(*) FROM torrent_links WHERE torrent_hash = ?1) WHERE hash = ?1",
                    params![torrent_hash],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
            Ok(removed)
        })
        .await
    }

    pub async fn list_links(&self, media_id: &str) -> Vec<String> {
        let media_id = media_id.to_owned();
        self.run(move |conn| {
            let mut stmt =
                match conn.prepare("SELECT torrent_hash FROM torrent_links WHERE media_id = ?1") {
                    Ok(s) => s,
                    Err(_) => return vec![],
                };
            let rows = stmt.query_map(params![media_id], |r| r.get(0)).ok();
            match rows {
                Some(r) => r.filter_map(|x| x.ok()).collect(),
                None => vec![],
            }
        })
        .await
    }

    /// Returns every (media_id, torrent_hash) link owned by a user in one query,
    /// so callers rendering a list don't issue one lookup per media item.
    pub async fn list_links_for_user(&self, user_id: &str) -> Vec<(String, String)> {
        let user_id = user_id.to_owned();
        self.run(move |conn| {
            let mut stmt = match conn
                .prepare("SELECT media_id, torrent_hash FROM torrent_links WHERE user_id = ?1")
            {
                Ok(s) => s,
                Err(_) => return vec![],
            };
            let rows = stmt
                .query_map(params![user_id], |r| Ok((r.get(0)?, r.get(1)?)))
                .ok();
            match rows {
                Some(r) => r.filter_map(|x| x.ok()).collect(),
                None => vec![],
            }
        })
        .await
    }

    /// Hashes of every torrent this user has linked from one of their library items.
    pub async fn linked_hashes(&self, user_id: &str) -> Vec<String> {
        let user_id = user_id.to_owned();
        self.run(move |conn| {
            let mut stmt = match conn
                .prepare("SELECT DISTINCT torrent_hash FROM torrent_links WHERE user_id = ?1")
            {
                Ok(s) => s,
                Err(_) => return vec![],
            };
            let rows = stmt.query_map(params![user_id], |r| r.get(0)).ok();
            match rows {
                Some(r) => r.filter_map(|x| x.ok()).collect(),
                None => vec![],
            }
        })
        .await
    }

    pub async fn user_links_torrent(&self, user_id: &str, hash: &str) -> bool {
        let user_id = user_id.to_owned();
        let hash = hash.to_owned();
        self.run(move |conn| {
            conn.query_row(
                "SELECT 1 FROM torrent_links WHERE user_id = ?1 AND torrent_hash = ?2 LIMIT 1",
                params![user_id, hash],
                |_| Ok(()),
            )
            .is_ok()
        })
        .await
    }

    pub async fn get_refcount(&self, hash: &str) -> Result<i64, String> {
        let hash = hash.to_owned();
        self.run(move |conn| {
            match conn.query_row(
                "SELECT refcount FROM torrents WHERE hash = ?1",
                params![hash],
                |r| r.get(0),
            ) {
                Ok(count) => Ok(count),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(0),
                Err(e) => Err(e.to_string()),
            }
        })
        .await
    }

    pub async fn is_pinned(&self, hash: &str) -> bool {
        let hash = hash.to_owned();
        self.run(move |conn| {
            conn.query_row(
                "SELECT pinned FROM torrents WHERE hash = ?1",
                params![hash],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
                != 0
        })
        .await
    }

    /// Returns the set of pinned torrent hashes in one query, so cache eviction
    /// doesn't hit the database once per candidate.
    pub async fn pinned_hashes(&self) -> Result<std::collections::HashSet<String>, String> {
        self.run(|conn| {
            let mut stmt = conn
                .prepare("SELECT hash FROM torrents WHERE pinned != 0")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn set_pinned(&self, hash: &str, pinned: bool) -> Result<(), String> {
        let hash = hash.to_owned();
        self.run(move |conn| {
            conn.execute(
                "UPDATE torrents SET pinned = ?1 WHERE hash = ?2",
                params![if pinned { 1 } else { 0 }, hash],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn update_media(&self, m: &SavedMedia) -> Result<(), String> {
        let m = m.clone();
        self.run(move |conn| {
            conn.execute(
                "UPDATE media_items SET title=?1, overview=?2, tags=?3 WHERE id=?4",
                params![m.title, m.overview, m.tags, m.id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn create_user(
        &self,
        username: &str,
        password_hash: &str,
        role: &str,
    ) -> Result<(), String> {
        let username = username.to_owned();
        let password_hash = password_hash.to_owned();
        let role = role.to_owned();
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO users(username,password,role) VALUES(?1,?2,?3)",
                params![username, password_hash, role],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn set_user_role(&self, username: &str, role: &str) -> Result<bool, String> {
        let username = username.to_owned();
        let role = role.to_owned();
        self.run(move |conn| {
            let updated = conn
                .execute(
                    "UPDATE users SET role = ?1 WHERE username = ?2",
                    params![role, username],
                )
                .map_err(|e| e.to_string())?;
            Ok(updated > 0)
        })
        .await
    }

    pub async fn set_user_password(
        &self,
        username: &str,
        password_hash: &str,
    ) -> Result<bool, String> {
        let username = username.to_owned();
        let password_hash = password_hash.to_owned();
        self.run(move |conn| {
            let updated = conn
                .execute(
                    "UPDATE users SET password = ?1 WHERE username = ?2",
                    params![password_hash, username],
                )
                .map_err(|e| e.to_string())?;
            Ok(updated > 0)
        })
        .await
    }

    pub async fn get_user(&self, username: &str) -> Option<(String, String, String)> {
        let username = username.to_owned();
        self.run(move |conn| {
            conn.query_row(
                "SELECT username,password,role FROM users WHERE username = ?1",
                params![username],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok()
        })
        .await
    }

    pub async fn user_exists(&self, username: &str) -> bool {
        self.get_user(username).await.is_some()
    }

    pub async fn has_admin(&self) -> bool {
        self.run(|conn| {
            conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0)
                > 0
        })
        .await
    }

    pub async fn create_session(
        &self,
        token: &str,
        username: &str,
        expires_at: i64,
    ) -> Result<(), String> {
        let token = token.to_owned();
        let username = username.to_owned();
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO sessions(token,username,created_at,expires_at) VALUES(?1,?2,?3,?4)",
                params![token, username, chrono_now(), expires_at],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    /// Resolves a session token and the user's current role in one query. This
    /// runs on every authenticated request, including every stream range, so
    /// avoiding a second serialized SQLite round trip matters.
    pub async fn session_identity(&self, token: &str) -> Option<(String, String)> {
        let token = token.to_owned();
        self.run(move |conn| {
            conn.query_row(
                "SELECT sessions.username, users.role FROM sessions \
                 JOIN users ON users.username = sessions.username \
                 WHERE sessions.token = ?1 \
                   AND (sessions.expires_at = 0 OR sessions.expires_at >= ?2)",
                params![token, chrono_now()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok()
        })
        .await
    }

    pub async fn session_user(&self, token: &str) -> Option<String> {
        let token = token.to_owned();
        self.run(move |conn| {
            let (username, expires): (String, i64) = conn
                .query_row(
                    "SELECT username,expires_at FROM sessions WHERE token = ?1",
                    params![token],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .ok()?;
            if expires > 0 && expires < chrono_now() {
                return None;
            }
            Some(username)
        })
        .await
    }

    pub async fn delete_session(&self, token: &str) -> Result<(), String> {
        let token = token.to_owned();
        self.run(move |conn| {
            conn.execute("DELETE FROM sessions WHERE token = ?1", params![token])
                .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn delete_other_sessions(
        &self,
        username: &str,
        keep_token: &str,
    ) -> Result<(), String> {
        let username = username.to_owned();
        let keep_token = keep_token.to_owned();
        self.run(move |conn| {
            conn.execute(
                "DELETE FROM sessions WHERE username = ?1 AND token != ?2",
                params![username, keep_token],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    /// Returns unexpired sessions as (token, created_at, expires_at).
    pub async fn list_sessions(&self, username: &str) -> Vec<(String, i64, i64)> {
        let username = username.to_owned();
        self.run(move |conn| {
            let Ok(mut stmt) = conn.prepare(
                "SELECT token,created_at,expires_at FROM sessions \
                 WHERE username = ?1 AND (expires_at = 0 OR expires_at >= ?2) \
                 ORDER BY created_at DESC",
            ) else {
                return Vec::new();
            };
            let now = chrono_now();
            let Ok(rows) = stmt.query_map(params![username, now], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            }) else {
                return Vec::new();
            };
            rows.collect::<Result<Vec<_>, _>>().unwrap_or_default()
        })
        .await
    }

    /// Deletes one session identified by a token prefix, never the keep token.
    pub async fn delete_session_prefix(
        &self,
        username: &str,
        prefix: &str,
        keep_token: &str,
    ) -> Result<usize, String> {
        let username = username.to_owned();
        let prefix = prefix.to_owned();
        let keep_token = keep_token.to_owned();
        self.run(move |conn| {
            conn.execute(
                "DELETE FROM sessions WHERE username = ?1 \
                 AND substr(token, 1, ?2) = ?3 AND token != ?4",
                params![username, prefix.len() as i64, prefix, keep_token],
            )
            .map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn delete_all_sessions(&self, username: &str) -> Result<(), String> {
        let username = username.to_owned();
        self.run(move |conn| {
            conn.execute(
                "DELETE FROM sessions WHERE username = ?1",
                params![username],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    /// Writes a consistent standalone copy of the database to `path`.
    pub async fn backup_to(&self, path: &std::path::Path) -> Result<(), String> {
        let target = path.to_path_buf();
        self.run(move |conn| {
            conn.execute("VACUUM INTO ?1", params![target.to_string_lossy().as_ref()])
                .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn cleanup_sessions(&self) {
        self.run(|conn| {
            let now = chrono_now();
            let _ = conn.execute(
                "DELETE FROM sessions WHERE expires_at > 0 AND expires_at < ?1",
                params![now],
            );
        })
        .await
    }

    pub async fn get_media_by_tmdb(
        &self,
        user_id: &str,
        tmdb_id: i64,
        media_type: &str,
    ) -> Option<SavedMedia> {
        let user_id = user_id.to_owned();
        let media_type = media_type.to_owned();
        self.run(move |conn| {
            conn.query_row(
                "SELECT id,user_id,tmdb_id,media_type,title,overview,poster,backdrop,year,rating,tags,created_at FROM media_items WHERE user_id = ?1 AND tmdb_id = ?2 AND media_type = ?3",
                params![user_id, tmdb_id, media_type],
                |r| Ok(SavedMedia {
                    id: r.get(0)?,
                    user_id: r.get(1)?,
                    tmdb_id: r.get(2)?,
                    media_type: r.get(3)?,
                    title: r.get(4)?,
                    overview: r.get(5)?,
                    poster: r.get(6)?,
                    backdrop: r.get(7)?,
                    year: r.get(8)?,
                    rating: r.get(9)?,
                    tags: r.get(10)?,
                    created_at: r.get(11)?,
                }),
            )
            .ok()
        })
        .await
    }

    pub async fn list_users(&self) -> Vec<(String, String, String)> {
        self.run(|conn| {
            let mut stmt = match conn.prepare("SELECT username,password,role FROM users") {
                Ok(s) => s,
                Err(_) => return vec![],
            };
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .ok();
            match rows {
                Some(r) => r.filter_map(|x| x.ok()).collect(),
                None => vec![],
            }
        })
        .await
    }

    /// The cached body for `key`, if it was stored less than `max_age_secs` ago.
    pub async fn tmdb_cache_get(&self, key: &str, max_age_secs: i64) -> Option<String> {
        let key = key.to_owned();
        self.run(move |conn| {
            conn.query_row(
                "SELECT body FROM tmdb_cache WHERE key = ?1 AND fetched_at >= ?2",
                params![key, chrono_now() - max_age_secs],
                |r| r.get(0),
            )
            .ok()
        })
        .await
    }

    pub async fn tmdb_cache_put(&self, key: &str, body: &str) -> Result<(), String> {
        let key = key.to_owned();
        let body = body.to_owned();
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO tmdb_cache(key,body,fetched_at) VALUES(?1,?2,?3) ON CONFLICT(key) DO UPDATE SET body=excluded.body, fetched_at=excluded.fetched_at",
                params![key, body, chrono_now()],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }

    pub async fn tmdb_cache_clear(&self) -> Result<usize, String> {
        self.run(|conn| {
            conn.execute("DELETE FROM tmdb_cache", [])
                .map_err(|e| e.to_string())
        })
        .await
    }

    /// Drops entries older than `max_age_secs`.
    pub async fn tmdb_cache_prune(&self, max_age_secs: i64) -> Result<usize, String> {
        self.run(move |conn| {
            conn.execute(
                "DELETE FROM tmdb_cache WHERE fetched_at < ?1",
                params![chrono_now() - max_age_secs],
            )
            .map_err(|e| e.to_string())
        })
        .await
    }

    pub async fn upsert_user(&self, username: &str, password_hash: &str) -> Result<(), String> {
        let username = username.to_owned();
        let password_hash = password_hash.to_owned();
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO users(username,password) VALUES(?1,?2) ON CONFLICT(username) DO UPDATE SET password=excluded.password",
                params![username, password_hash],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .await
    }
}

fn chrono_now() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(hash: &str, owner: &str) -> SavedTorrent {
        SavedTorrent {
            hash: hash.into(),
            link: format!("magnet:?xt=urn:btih:{hash}"),
            title: String::new(),
            category: String::new(),
            poster: String::new(),
            data: String::new(),
            cache_dir: String::new(),
            owner: Some(owner.into()),
            allow_trackers: true,
            saved_at: 0,
        }
    }

    fn media(id: &str, user: &str) -> SavedMedia {
        SavedMedia {
            id: id.into(),
            user_id: user.into(),
            tmdb_id: 1,
            media_type: "movie".into(),
            title: id.into(),
            overview: String::new(),
            poster: String::new(),
            backdrop: String::new(),
            year: String::new(),
            rating: 0.0,
            tags: String::new(),
            created_at: 0,
        }
    }

    #[test]
    fn queued_operations_do_not_consume_the_blocking_pool() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(2)
            .build()
            .unwrap();

        runtime.block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let storage = Arc::new(Storage::new(&dir.path().join("ferocast.db")).await.unwrap());
            let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();

            let first_storage = Arc::clone(&storage);
            let first = tokio::spawn(async move {
                first_storage
                    .run(move |_| {
                        let _ = entered_tx.send(());
                        let _ = release_rx.recv();
                    })
                    .await
            });
            entered_rx.await.unwrap();

            let mut waiters = Vec::new();
            for _ in 0..8 {
                let waiter_storage = Arc::clone(&storage);
                waiters.push(tokio::spawn(async move {
                    waiter_storage.run(|_| {}).await;
                }));
            }
            // Let every waiter reach the queue before scheduling unrelated
            // blocking work.
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;

            let marker = tokio::task::spawn_blocking(|| 42usize);
            let marker_result =
                tokio::time::timeout(std::time::Duration::from_secs(1), marker).await;

            let _ = release_tx.send(());
            first.await.unwrap();
            for waiter in waiters {
                waiter.await.unwrap();
            }

            assert!(matches!(marker_result, Ok(Ok(42))));
        });
    }

    #[tokio::test]
    async fn delete_user_keeps_torrents_still_linked_by_others() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db = std::env::temp_dir().join(format!("ferocast-storage-{nanos}.db"));
        let s = Storage::new(&db).await.unwrap();
        s.create_user("carol", "x", "user").await.unwrap();
        s.create_user("dave", "x", "user").await.unwrap();
        s.create_session("tok", "carol", 0).await.unwrap();
        s.save_torrent("shared", &saved("shared", "carol"))
            .await
            .unwrap();
        s.save_torrent("private", &saved("private", "carol"))
            .await
            .unwrap();
        s.create_media(&media("dave-m", "dave")).await.unwrap();
        s.create_media(&media("carol-m", "carol")).await.unwrap();
        s.link_torrent("dave", "dave-m", "shared").await.unwrap();
        s.link_torrent("carol", "carol-m", "shared").await.unwrap();
        s.link_torrent("carol", "carol-m", "private").await.unwrap();

        let del = s.delete_user("carol").await.unwrap();

        assert_eq!(del.removed_torrents, vec!["private".to_string()]);
        assert_eq!(del.detached_torrents, vec!["shared".to_string()]);
        assert!(s.get_torrent("private").await.is_none());
        let shared = s.get_torrent("shared").await.unwrap();
        assert_eq!(shared.owner, None);
        assert_eq!(s.get_refcount("shared").await.unwrap(), 1);
        assert_eq!(s.list_links("dave-m").await, vec!["shared".to_string()]);
        assert!(s.get_user("carol").await.is_none());
        assert!(s.session_user("tok").await.is_none());
        let _ = std::fs::remove_file(&db);
    }

    #[tokio::test]
    async fn legacy_local_cleanup_preserves_shared_torrents() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db = std::env::temp_dir().join(format!("ferocast-local-{nanos}.db"));
        let s = Storage::new(&db).await.unwrap();
        s.create_user(" Local ", "x", "admin").await.unwrap();
        s.create_user("dave", "x", "user").await.unwrap();
        s.create_session("legacy", " Local ", 0).await.unwrap();
        s.save_torrent("shared", &saved("shared", " Local "))
            .await
            .unwrap();
        s.save_torrent("private", &saved("private", "local"))
            .await
            .unwrap();
        s.create_media(&media("local-m", " Local ")).await.unwrap();
        s.create_media(&media("dave-m", "dave")).await.unwrap();
        s.link_torrent("dave", "dave-m", "shared").await.unwrap();
        s.link_torrent(" Local ", "local-m", "shared")
            .await
            .unwrap();
        s.link_torrent(" Local ", "local-m", "private")
            .await
            .unwrap();

        assert_eq!(s.delete_legacy_local_library().await.unwrap(), 1);
        assert!(s.get_user(" Local ").await.is_none());
        assert!(s.session_user("legacy").await.is_none());
        assert!(s.get_torrent("private").await.is_none());
        let shared = s.get_torrent("shared").await.unwrap();
        assert_eq!(shared.owner, None);
        assert_eq!(s.get_refcount("shared").await.unwrap(), 1);
        assert_eq!(s.list_links("dave-m").await, vec!["shared".to_string()]);
        let _ = std::fs::remove_file(&db);
    }

    #[tokio::test]
    async fn session_identity_returns_the_current_role() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(&dir.path().join("ferocast.db")).await.unwrap();
        s.create_user("alice", "hash", "admin").await.unwrap();
        s.create_session("token", "alice", 0).await.unwrap();
        assert_eq!(
            s.session_identity("token").await,
            Some(("alice".to_string(), "admin".to_string()))
        );
        assert!(s.session_identity("missing").await.is_none());
    }

    #[tokio::test]
    async fn ping_reports_a_working_database() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(&dir.path().join("ferocast.db")).await.unwrap();
        assert!(s.ping().await.is_ok());
    }

    /// A database in the frozen 0.1.0 schema (user_version 2), mirroring
    /// `init_schema` at the baseline. Do not update this fixture when the
    /// schema changes; the next version's upgrade test starts here.
    fn baseline_v2_database(path: &std::path::Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE torrents (
                hash TEXT PRIMARY KEY, link TEXT NOT NULL,
                title TEXT NOT NULL DEFAULT '', category TEXT NOT NULL DEFAULT '',
                poster TEXT NOT NULL DEFAULT '', data TEXT NOT NULL DEFAULT '',
                saved_at INTEGER NOT NULL DEFAULT 0,
                refcount INTEGER NOT NULL DEFAULT 0,
                cache_dir TEXT NOT NULL DEFAULT '',
                pinned INTEGER NOT NULL DEFAULT 0,
                owner TEXT,
                allow_trackers INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE viewed (
                user_id TEXT NOT NULL, hash TEXT NOT NULL,
                file_index INTEGER NOT NULL, time_code REAL NOT NULL,
                duration REAL NOT NULL DEFAULT 0,
                watched INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(user_id, hash, file_index)
            );
            CREATE TABLE users (
                username TEXT PRIMARY KEY, password TEXT NOT NULL,
                role TEXT NOT NULL DEFAULT 'user'
            );
            CREATE TABLE sessions (
                token TEXT PRIMARY KEY, username TEXT NOT NULL,
                created_at INTEGER NOT NULL DEFAULT 0,
                expires_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE media_items (
                id TEXT PRIMARY KEY, user_id TEXT NOT NULL,
                tmdb_id INTEGER NOT NULL, media_type TEXT NOT NULL,
                title TEXT NOT NULL, overview TEXT NOT NULL DEFAULT '',
                poster TEXT NOT NULL DEFAULT '', backdrop TEXT NOT NULL DEFAULT '',
                year TEXT NOT NULL DEFAULT '', rating REAL NOT NULL DEFAULT 0,
                tags TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL DEFAULT 0,
                UNIQUE(user_id, tmdb_id, media_type)
            );
            CREATE TABLE tmdb_cache (
                key TEXT PRIMARY KEY, body TEXT NOT NULL, fetched_at INTEGER NOT NULL
            );
            CREATE TABLE torrent_links (
                id TEXT PRIMARY KEY, user_id TEXT NOT NULL, media_id TEXT NOT NULL,
                torrent_hash TEXT NOT NULL, created_at INTEGER NOT NULL DEFAULT 0,
                UNIQUE(user_id, media_id, torrent_hash)
            );
            INSERT INTO users(username, password, role)
                VALUES ('admin', 'hash', 'admin'), ('bob', 'hash', 'user');
            INSERT INTO torrents(hash, link, title, owner)
                VALUES ('hash1', 'magnet:?xt=urn:btih:hash1', 'owned', 'bob');
            INSERT INTO viewed(user_id, hash, file_index, time_code)
                VALUES ('bob', 'hash1', 2, 33.0);
            PRAGMA user_version = 2;
            "#,
        )
        .unwrap();
    }

    /// A database from a pre-0.1.0 unstable build: ferocast tables exist
    /// (some without columns later schema versions added, e.g. sessions
    /// expiry) at an older user_version.
    fn pre_release_database(path: &std::path::Path, version: i64) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(&format!(
            r#"
            CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
            CREATE TABLE users (username TEXT PRIMARY KEY, password TEXT NOT NULL);
            CREATE TABLE torrents (
                hash TEXT PRIMARY KEY, link TEXT NOT NULL, title TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE viewed (
                hash TEXT NOT NULL, file_index INTEGER NOT NULL, time_code REAL NOT NULL,
                PRIMARY KEY(hash, file_index)
            );
            CREATE TABLE sessions (token TEXT PRIMARY KEY, username TEXT NOT NULL);
            CREATE TABLE media_items (
                id TEXT PRIMARY KEY, user_id TEXT NOT NULL, tmdb_id INTEGER NOT NULL,
                media_type TEXT NOT NULL, title TEXT NOT NULL
            );
            CREATE TABLE tmdb_cache (
                key TEXT PRIMARY KEY, body TEXT NOT NULL, fetched_at INTEGER NOT NULL
            );
            CREATE TABLE torrent_links (
                id TEXT PRIMARY KEY, user_id TEXT NOT NULL, media_id TEXT NOT NULL,
                torrent_hash TEXT NOT NULL
            );
            INSERT INTO users(username, password) VALUES ('admin', 'hash');
            PRAGMA user_version = {version};
            "#
        ))
        .unwrap();
    }

    #[tokio::test]
    async fn fresh_database_is_stamped_at_the_baseline_schema() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ferocast.db");

        let s = Storage::new(&db).await.unwrap();
        s.set_setting("marker", "fresh").await.unwrap();
        drop(s);

        let conn = Connection::open(&db).unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);

        let s = Storage::new(&db).await.unwrap();
        assert_eq!(s.get_setting("marker").await.as_deref(), Some("fresh"));
    }

    #[tokio::test]
    async fn baseline_database_reopens_with_its_data() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ferocast.db");
        baseline_v2_database(&db);

        let s = Storage::new(&db).await.unwrap();
        let (_, _, role) = s.get_user("bob").await.unwrap();
        assert_eq!(role, "user");
        assert_eq!(
            s.list_viewed("bob", "hash1").await,
            vec![(2, 33.0, 0.0, false)]
        );
        drop(s);

        // Reopening a current-schema database is a no-op and keeps data.
        let s = Storage::new(&db).await.unwrap();
        assert_eq!(
            s.list_viewed("bob", "hash1").await,
            vec![(2, 33.0, 0.0, false)]
        );
    }

    #[tokio::test]
    async fn pre_release_databases_are_refused_before_schema_creation() {
        for version in [0, 1] {
            let dir = tempfile::tempdir().unwrap();
            let db = dir.path().join("ferocast.db");
            pre_release_database(&db, version);

            let err = Storage::new(&db)
                .await
                .err()
                .expect("older database must be refused");
            assert!(err.contains("predates"), "{err}");
            assert!(err.contains("fresh data directory"), "{err}");
        }
    }

    #[tokio::test]
    async fn newer_database_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("future.db");
        {
            let conn = Connection::open(&db).unwrap();
            conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        let err = Storage::new(&db)
            .await
            .err()
            .expect("older database must be refused");
        assert!(err.contains("newer than this build supports"), "{err}");
    }

    #[tokio::test]
    async fn media_pages_filter_sort_and_limit_in_sql() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(&dir.path().join("ferocast.db")).await.unwrap();
        for (id, title, rating) in [
            ("a", "Alpha", 5.0),
            ("b", "Beta", 1.0),
            ("c", "Alpine", 3.0),
        ] {
            let mut item = media(id, "user");
            item.tmdb_id = id.len() as i64 + rating as i64;
            item.title = title.into();
            item.rating = rating;
            s.create_media(&item).await.unwrap();
        }

        let page = s
            .list_media_page("user", Some("alp"), Some("rating"), Some(1), 0)
            .await;
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].id, "a");

        let page = s
            .list_media_page("user", Some("alp"), Some("rating"), Some(1), 1)
            .await;
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].id, "c");

        let page = s
            .list_media_page("user", None, Some("title"), None, 0)
            .await;
        assert_eq!(
            page.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c", "b"]
        );

        // The default order is newest first. Insertion order is the tie-breaker
        // when several items share the same one-second timestamp.
        let page = s.list_media_page("user", None, None, None, 0).await;
        assert_eq!(
            page.iter().map(|item| item.id.as_str()).collect::<Vec<_>>(),
            vec!["c", "b", "a"]
        );
        assert!(page.iter().all(|item| item.created_at > 0));
    }

    #[tokio::test]
    async fn viewed_entries_are_batched_for_a_user() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(&dir.path().join("ferocast.db")).await.unwrap();
        s.create_user("user", "hash", "user").await.unwrap();
        s.save_torrent("torrent", &saved("torrent", "user"))
            .await
            .unwrap();
        let mut item = media("media", "user");
        item.tmdb_id = 1;
        s.create_media(&item).await.unwrap();
        s.link_torrent("user", "media", "torrent").await.unwrap();
        s.mark_viewed("user", "torrent", 2, 120.5, 300.0, false)
            .await
            .unwrap();
        s.mark_viewed("other", "torrent", 2, 15.0, 300.0, false)
            .await
            .unwrap();
        s.mark_viewed("user", "torrent", 3, 0.0, 300.0, true)
            .await
            .unwrap();

        assert_eq!(
            s.list_viewed_for_user("user").await,
            vec![
                ("torrent".to_string(), 2, 120.5, 300.0, false),
                ("torrent".to_string(), 3, 0.0, 300.0, true),
            ]
        );
        assert_eq!(
            s.list_viewed("other", "torrent").await,
            vec![(2, 15.0, 300.0, false)]
        );
        assert_eq!(
            s.list_viewed("user", "torrent").await,
            vec![(2, 120.5, 300.0, false), (3, 0.0, 300.0, true)]
        );
        // "other" has progress but no library link, so continue-watching skips it.
        assert!(s.list_viewed_for_user("other").await.is_empty());
        assert!(s.list_viewed_for_user("nobody").await.is_empty());
    }

    #[tokio::test]
    async fn noop_unlink_does_not_change_refcount() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let db = std::env::temp_dir().join(format!("ferocast-refcount-{nanos}.db"));
        let s = Storage::new(&db).await.unwrap();
        s.create_user("carol", "x", "user").await.unwrap();
        s.create_user("dave", "x", "user").await.unwrap();
        s.save_torrent("shared", &saved("shared", "carol"))
            .await
            .unwrap();
        s.create_media(&media("carol-m", "carol")).await.unwrap();
        s.create_media(&media("dave-m", "dave")).await.unwrap();
        s.link_torrent("carol", "carol-m", "shared").await.unwrap();
        s.link_torrent("dave", "dave-m", "shared").await.unwrap();

        for _ in 0..3 {
            assert!(
                !s.unlink_torrent("carol", "carol-m", "missing")
                    .await
                    .unwrap()
            );
        }
        assert_eq!(s.get_refcount("shared").await.unwrap(), 2);
        assert!(
            s.unlink_torrent("carol", "carol-m", "shared")
                .await
                .unwrap()
        );
        assert_eq!(s.get_refcount("shared").await.unwrap(), 1);
        let _ = std::fs::remove_file(&db);
    }

    #[tokio::test]
    async fn torrent_saved_at_is_set_once_and_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let s = Storage::new(&dir.path().join("ferocast.db")).await.unwrap();
        let mut torrent = saved("hash", "user");
        s.save_torrent("hash", &torrent).await.unwrap();

        let first = s.get_torrent("hash").await.unwrap();
        assert!(first.saved_at > 0);

        torrent.saved_at = first.saved_at;
        torrent.title = "updated title".into();
        s.save_torrent("hash", &torrent).await.unwrap();

        let second = s.get_torrent("hash").await.unwrap();
        assert_eq!(second.saved_at, first.saved_at);
        assert_eq!(second.title, "updated title");
    }
}
