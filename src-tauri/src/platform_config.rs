//! This application's `platform.json` (`spec/20` R-20.21: the base address and the routes), at `<app local data dir>/lumi/platform.json`,
//! read as `platform::Config::from_json` (the keys are `base_address` and `routes.infer|decide|embed`). It holds route names and an
//! address, never a credential. The person writes it; nothing is copied into it.

use lumi::platform::Config;
use serde_json::Value;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

/// This application's file: `<app local data dir>/lumi/platform.json`.
pub fn path(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_local_data_dir().map(|d| d.join("lumi").join("platform.json")).map_err(|e| e.to_string())
}

/// The configuration in `file`; empty (no route) when the file is absent or is not JSON.
pub fn read(file: &Path) -> Config {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .map(|v| Config::from_json(&v))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("casement-platform-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    #[test]
    fn an_absent_or_unparsable_file_reads_as_no_route() {
        let dir = scratch("read");
        assert_eq!(read(&dir.join("none.json")).routes.infer, None);
        std::fs::write(dir.join("x.json"), "][").expect("write");
        assert_eq!(read(&dir.join("x.json")).routes.infer, None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
