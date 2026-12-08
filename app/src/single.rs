//! One island per user session: an exclusive lock on a file in Application Support.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::PathBuf;

fn lock_path() -> Option<PathBuf> {
    crate::settings::config::default_path().map(|p| p.with_file_name("instance.lock"))
}

/// Take the instance lock. Keep the returned file alive for the whole process.
/// `Err` with kind `WouldBlock` means another instance is running.
pub fn acquire() -> io::Result<File> {
    let path = lock_path().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME not set"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(io::Error::new(io::ErrorKind::WouldBlock, "already running")),
        Err(TryLockError::Error(e)) => Err(e),
    }
}
