//! A temporary folder for the tests, removed when it drops. the earlier application's tests use the `tempfile` crate; this application does not depend on
//! it, so the standard library does the same job here (a unique folder under `std::env::temp_dir()`). A test never touches a donor's real
//! folder: every file it writes is under one of these.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A folder that is deleted, with everything in it, when the value drops.
pub(crate) struct TempDir(PathBuf);

/// Makes a new, empty, unique folder.
pub(crate) fn tempdir() -> std::io::Result<TempDir> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir =
        std::env::temp_dir().join(format!("casement-vault-test-{}-{}-{nanos}", std::process::id(), COUNT.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir)?;
    Ok(TempDir(dir))
}

impl TempDir {
    /// The folder's path.
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
