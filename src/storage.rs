//! Where the game keeps its small save files (records, tuning, bindings).
//!
//! On desktop they sit in the working directory, so they are easy to find and
//! edit. An Android app's working directory is `/`, which it cannot write, so
//! there they go in the app's private files directory instead.

use std::path::PathBuf;

/// The path to save `name` at.
pub fn data_path(name: &str) -> PathBuf {
    #[cfg(target_os = "android")]
    {
        let cmdline = std::fs::read("/proc/self/cmdline").unwrap_or_default();
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        if let Some(dir) = android_files_dir(&cmdline, &status) {
            let _ = std::fs::create_dir_all(&dir);
            return dir.join(name);
        }
    }
    PathBuf::from(name)
}

/// An Android app's private files directory, from its process's
/// `/proc/self/cmdline` and `/proc/self/status` - no JNI round trip needed.
///
/// The process is named after its package, and Android gives each device
/// user (a secondary user, a work profile) a block of 100000 uids, so the
/// uid says whose data directory is the app's own.
#[cfg(any(target_os = "android", test))]
fn android_files_dir(cmdline: &[u8], status: &str) -> Option<PathBuf> {
    let end = cmdline
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(cmdline.len());
    let package = std::str::from_utf8(&cmdline[..end]).ok()?;
    if package.is_empty() || package.contains('/') {
        return None;
    }
    let uid: u32 = status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let user = uid / 100_000;
    Some(PathBuf::from(format!("/data/user/{user}/{package}/files")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_directory_follows_the_package_and_the_user() {
        let status = "Name:\tgame\nUid:\t10216\t10216\t10216\t10216\n";
        assert_eq!(
            android_files_dir(b"com.buggymadness.game\0", status),
            Some(PathBuf::from("/data/user/0/com.buggymadness.game/files"))
        );
        let work_profile = "Uid:\t1010216\t1010216\t1010216\t1010216\n";
        assert_eq!(
            android_files_dir(b"com.buggymadness.game\0", work_profile),
            Some(PathBuf::from("/data/user/10/com.buggymadness.game/files"))
        );
        assert_eq!(android_files_dir(b"", status), None);
        assert_eq!(android_files_dir(b"com.buggymadness.game", ""), None);
    }
}
