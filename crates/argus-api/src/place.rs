//! Where the host keeps its data and serves its socket unless its settings say otherwise.
//! The host's defaults and the `argus` CLI both read these, so they cannot disagree.
//!
//! `var` reads the environment as `std::env::var` would. XDG variables win when they
//! are absolute, as the XDG Base Directory spec says; otherwise each OS gets its
//! native location.

use std::path::PathBuf;

fn absolute(var: &impl Fn(&str) -> Option<String>, name: &str) -> Option<PathBuf> {
    var(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// `$HOME`, or `%USERPROFILE%` on Windows, when set to an absolute path.
pub fn home(var: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    absolute(var, "HOME").or_else(|| {
        #[cfg(windows)]
        {
            absolute(var, "USERPROFILE")
        }
        #[cfg(not(windows))]
        {
            None
        }
    })
}

/// `$XDG_DATA_HOME/argus`, else the OS data directory:
/// Linux `~/.local/share/argus`, macOS `~/Library/Application Support/argus`,
/// Windows `%LOCALAPPDATA%/argus` (or `~/AppData/Local/argus`).
pub fn data_root(var: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(data) = absolute(var, "XDG_DATA_HOME") {
        return Some(data.join("argus"));
    }
    #[cfg(target_os = "macos")]
    let data = home(var)?.join("Library").join("Application Support");
    #[cfg(windows)]
    let data = match absolute(var, "LOCALAPPDATA") {
        Some(data) => data,
        None => home(var)?.join("AppData").join("Local"),
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let data = home(var)?.join(".local").join("share");
    Some(data.join("argus"))
}

/// `$XDG_CONFIG_HOME/argus/config.json`, else the OS config directory:
/// Linux `~/.config/argus/config.json`, macOS
/// `~/Library/Application Support/argus/config.json`, Windows
/// `%APPDATA%/argus/config.json` (or `~/AppData/Roaming/argus/config.json`).
pub fn config_file(var: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(config) = absolute(var, "XDG_CONFIG_HOME") {
        return Some(config.join("argus").join("config.json"));
    }
    #[cfg(target_os = "macos")]
    let config = home(var)?.join("Library").join("Application Support");
    #[cfg(windows)]
    let config = match absolute(var, "APPDATA") {
        Some(config) => config,
        None => home(var)?.join("AppData").join("Roaming"),
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let config = home(var)?.join(".config");
    Some(config.join("argus").join("config.json"))
}

/// `$XDG_RUNTIME_DIR/argus.sock`; otherwise a file in the data root: `argus.sock` on
/// Unix, or the loopback endpoint file `argus.endpoint` on Windows.
pub fn socket(var: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(run) = absolute(var, "XDG_RUNTIME_DIR") {
        return Some(run.join("argus.sock"));
    }
    #[cfg(windows)]
    return Some(data_root(var)?.join("argus.endpoint"));
    #[cfg(not(windows))]
    return Some(data_root(var)?.join("argus.sock"));
}
