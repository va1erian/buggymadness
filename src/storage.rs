//! Where the game keeps its small save files (records, tuning).
//!
//! On desktop they sit in the working directory, so they are easy to find and
//! edit. An Android app's working directory is `/`, which it cannot write, so
//! there they go in the app's private files directory instead.

use std::path::PathBuf;

/// The path to save `name` at.
pub fn data_path(name: &str) -> PathBuf {
    #[cfg(target_os = "android")]
    {
        // An app process is named after its package, and its private files
        // live under that name - no JNI round trip needed to find them.
        let package = std::fs::read("/proc/self/cmdline")
            .ok()
            .and_then(|raw| {
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                String::from_utf8(raw[..end].to_vec()).ok()
            })
            .filter(|package| !package.is_empty());
        if let Some(package) = package {
            let dir = PathBuf::from(format!("/data/data/{package}/files"));
            let _ = std::fs::create_dir_all(&dir);
            return dir.join(name);
        }
    }
    PathBuf::from(name)
}
