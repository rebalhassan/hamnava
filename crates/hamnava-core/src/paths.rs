//! Platform-correct persistent storage paths.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

fn resolve(env: &dyn Fn(&str) -> Option<OsString>, windows: bool) -> (PathBuf, PathBuf) {
    let home = env("HOME").map_or_else(|| PathBuf::from("."), PathBuf::from);
    let config = if windows {
        env("APPDATA").map_or_else(|| home.join("AppData/Roaming"), PathBuf::from)
    } else {
        env("XDG_CONFIG_HOME")
            .filter(|value| !value.is_empty())
            .map_or_else(|| home.join(".config"), PathBuf::from)
    };
    let data = if windows {
        env("LOCALAPPDATA").map_or_else(|| home.join("AppData/Local"), PathBuf::from)
    } else {
        env("XDG_DATA_HOME")
            .filter(|value| !value.is_empty())
            .map_or_else(|| home.join(".local/share"), PathBuf::from)
    };
    (config.join("hamnava"), data.join("hamnava"))
}

/// Returns the platform's Hamnava configuration directory.
///
/// # Examples
/// ```
/// assert!(hamnava_core::paths::config_dir().ends_with("hamnava"));
/// ```
#[must_use]
pub fn config_dir() -> PathBuf {
    resolve(&|key| std::env::var_os(key), cfg!(windows)).0
}

/// Returns the platform's Hamnava local-data directory.
///
/// # Examples
/// ```
/// assert!(hamnava_core::paths::data_dir().ends_with("hamnava"));
/// ```
#[must_use]
pub fn data_dir() -> PathBuf {
    resolve(&|key| std::env::var_os(key), cfg!(windows)).1
}

pub(crate) fn migrate_legacy(new: &Path, old: &Path) {
    if !cfg!(windows) || new.exists() || !old.is_file() {
        return;
    }
    // A SQLite database with a WAL cannot safely be migrated by copying its main file.
    if old.with_extension("db-wal").exists() {
        tracing::warn!("legacy database has a WAL; close the old app before migration");
        return;
    }
    let copy = || -> std::io::Result<()> {
        if let Some(parent) = new.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut source = std::fs::File::open(old)?;
        let mut target = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(new)?;
        std::io::copy(&mut source, &mut target)?;
        target.sync_all()
    };
    match copy() {
        Ok(()) => tracing::info!("migrated legacy Hamnava data"),
        Err(error) => tracing::warn!(%error, "legacy Hamnava data migration failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_uses_roaming_config_and_local_data() {
        let env = |key: &str| match key {
            "APPDATA" => Some("C:/Roaming".into()),
            "LOCALAPPDATA" => Some("C:/Local".into()),
            _ => None,
        };
        assert_eq!(
            resolve(&env, true),
            (
                PathBuf::from("C:/Roaming/hamnava"),
                PathBuf::from("C:/Local/hamnava")
            )
        );
    }
    #[test]
    fn linux_falls_back_to_home() {
        let env = |key: &str| (key == "HOME").then(|| OsString::from("/home/user"));
        assert_eq!(
            resolve(&env, false),
            (
                PathBuf::from("/home/user/.config/hamnava"),
                PathBuf::from("/home/user/.local/share/hamnava")
            )
        );
    }
}
