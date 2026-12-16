use std::fs::File;
use std::path::Path;

use crate::native_runtime::Host;

pub(crate) fn shutdown(_app: &Host) {}

/// Holds an exclusive lock on a file named after the identifier, so a second
/// start with the same identifier exits instead of writing the same settings
/// and history. The kernel drops the lock when the process ends, even on a crash.
/// Returns `None` when another instance holds it.
// shortcut: the second start only exits; raising the first window needs IPC, add it with a D-Bus or socket handoff.
pub(crate) fn acquire(dir: &Path, id: &str) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(dir)?;
    let file = File::create(dir.join(format!("{id}.lock")))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

