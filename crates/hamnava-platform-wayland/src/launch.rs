//! Launch installed desktop entries without invoking a shell.
use async_trait::async_trait;
use hamnava_platform::{valid_app_id, AppLauncher, PlatformError};
use std::path::PathBuf;

fn find_desktop_file(id: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    if !valid_app_id(id) {
        return None;
    }
    let name = if id.ends_with(".desktop") {
        id.to_owned()
    } else {
        format!("{id}.desktop")
    };
    dirs.iter()
        .map(|dir| dir.join("applications").join(&name))
        .find(|path| path.is_file())
}

/// Launches installed XDG desktop entries.
pub struct DesktopLauncher;

#[async_trait]
impl AppLauncher for DesktopLauncher {
    async fn launch(&self, app_id: &str) -> Result<(), PlatformError> {
        if !valid_app_id(app_id) {
            return Err(PlatformError::Unavailable(
                "invalid application identifier".into(),
            ));
        }
        let mut dirs = Vec::new();
        if let Some(home) = std::env::var_os("XDG_DATA_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
        {
            dirs.push(home);
        }
        dirs.extend(std::env::split_paths(
            &std::env::var_os("XDG_DATA_DIRS")
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "/usr/local/share:/usr/share".into()),
        ));
        let id = app_id.to_owned();
        let path = tokio::task::spawn_blocking(move || find_desktop_file(&id, &dirs))
            .await
            .map_err(|e| PlatformError::Unavailable(e.to_string()))?
            .ok_or_else(|| PlatformError::Unavailable("application is not installed".into()))?;
        let status = tokio::process::Command::new("gio")
            .arg("launch")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .status()
            .await?;
        if status.success() {
            Ok(())
        } else {
            Err(PlatformError::Unavailable(
                "desktop application failed to launch".into(),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_file_is_found_in_xdg_data_dirs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("applications")).unwrap();
        let path = dir.path().join("applications/org.kde.kwrite.desktop");
        std::fs::write(&path, "[Desktop Entry]\n").unwrap();
        assert_eq!(
            find_desktop_file("org.kde.kwrite", &[dir.path().to_path_buf()]),
            Some(path)
        );
        assert_eq!(
            find_desktop_file("kwrite", &[dir.path().to_path_buf()]),
            None
        );
        assert_eq!(
            find_desktop_file("../kwrite", &[dir.path().to_path_buf()]),
            None
        );
    }
}
