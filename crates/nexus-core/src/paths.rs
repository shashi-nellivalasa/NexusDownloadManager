//! Well-known locations of Nexus's per-user data.
//!
//! The layout must stay in sync with `nexus-native-host`, which reads `ipc.json`
//! from the same directory to find the running app.

use std::path::PathBuf;

/// Environment variable that overrides the data directory (tests, portable mode, Android).
pub const DATA_DIR_ENV: &str = "NEXUS_DATA_DIR";

/// Environment variable that overrides the default downloads directory (Android).
pub const DOWNLOAD_DIR_ENV: &str = "NEXUS_DOWNLOAD_DIR";

/// Per-user application data directory.
///
/// * Windows: `%APPDATA%\Nexus`
/// * Linux:   `$XDG_DATA_HOME/nexus` (default `~/.local/share/nexus`)
/// * macOS:   `~/Library/Application Support/Nexus`
///
/// A `portable.txt` file next to the executable switches to `<exe dir>/data`.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(DATA_DIR_ENV) {
        return PathBuf::from(dir);
    }
    if let Some(portable) = portable_dir() {
        return portable;
    }
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "linux") {
        base.join("nexus")
    } else {
        base.join("Nexus")
    }
}

fn portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    dir.join("portable.txt").exists().then(|| dir.join("data"))
}

pub fn database_path() -> PathBuf {
    data_dir().join("nexus.db")
}

pub fn ipc_file() -> PathBuf {
    data_dir().join("ipc.json")
}

pub fn logs_dir() -> PathBuf {
    data_dir().join("logs")
}

/// Directory for managed tools (yt-dlp, ffmpeg).
pub fn tools_dir() -> PathBuf {
    data_dir().join("tools")
}

/// Returns `true` when `dir` exists (or can be created) and accepts file creation.
pub fn is_dir_writable(dir: &std::path::Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let probe = dir.join(format!(".nexus-write-probe-{}-{nanos}", std::process::id()));
    let ok = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .is_ok();
    if ok {
        let _ = std::fs::remove_file(&probe);
    }
    ok
}

/// Default folder for finished downloads (`~/Downloads/Nexus` style is avoided:
/// IDM users expect category sub-folders directly under Downloads).
pub fn default_download_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os(DOWNLOAD_DIR_ENV) {
        return PathBuf::from(dir);
    }
    if cfg!(target_os = "android") {
        let public = PathBuf::from("/storage/emulated/0/Download");
        if is_dir_writable(&public) {
            return public;
        }
    }
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn ensure_dirs() -> std::io::Result<()> {
    std::fs::create_dir_all(data_dir())?;
    std::fs::create_dir_all(logs_dir())?;
    std::fs::create_dir_all(tools_dir())?;
    Ok(())
}
