use std::fs::{File, OpenOptions};
use std::path::Path;

pub const LOCK_FILE: &str = "ferocast.lock";

/// An advisory lock that prevents two processes from opening the same data
/// directory at once. The port bind is a second line of defense, but this
/// catches the dangerous case where two instances run migrations against one
/// SQLite database.
pub struct DataDirLock {
    _file: File,
}

pub fn acquire(data_dir: &Path) -> Result<DataDirLock, String> {
    let path = data_dir.join(LOCK_FILE);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("cannot open data directory lock {}: {e}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(DataDirLock { _file: file }),
        Err(std::fs::TryLockError::WouldBlock) => Err(format!(
            "another ferocast instance is already using {}",
            data_dir.display()
        )),
        Err(std::fs::TryLockError::Error(e)) => {
            // Advisory locks are not supported on every filesystem. Do not
            // turn an unsupported lock into a startup failure.
            tracing::warn!("could not lock data directory {}: {e}", data_dir.display());
            Ok(DataDirLock { _file: file })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::acquire;

    #[cfg(unix)]
    #[test]
    fn a_second_instance_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let _first = acquire(dir.path()).unwrap();
        assert!(acquire(dir.path()).is_err());
    }

    #[test]
    fn the_lock_is_released_when_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let first = acquire(dir.path()).unwrap();
        drop(first);
        assert!(acquire(dir.path()).is_ok());
    }
}
