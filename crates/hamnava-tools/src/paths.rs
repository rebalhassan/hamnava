//! Path confinement: every path a tool touches must resolve inside a folder
//! the user granted, after the OS has followed symlinks, junctions and short
//! names, and must not fall in a denied folder.

use std::path::{Component, Path, PathBuf};

use crate::error::ToolsError;

/// Device names Windows reserves in every folder; refused on every OS so a
/// path means the same thing everywhere.
const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// The folders a run may use, and the protected folders inside them it may not.
#[derive(Debug, Clone)]
pub struct PathGuard {
    granted: Vec<PathBuf>,
    denied: Vec<PathBuf>,
}

impl PathGuard {
    /// A guard over `granted`, minus anything under `denied`. Folders are
    /// kept in canonical form when they exist and are checked again at each
    /// use, so one that disappears later is reported then.
    ///
    /// # Examples
    /// ```
    /// use hamnava_tools::PathGuard;
    /// let dir = tempfile::tempdir().unwrap();
    /// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
    /// assert_eq!(guard.roots(), [std::fs::canonicalize(dir.path()).unwrap()]);
    /// ```
    #[must_use]
    pub fn new(granted: Vec<PathBuf>, denied: Vec<PathBuf>) -> Self {
        let granted = granted
            .into_iter()
            .map(|root| std::fs::canonicalize(&root).unwrap_or(root))
            .collect();
        Self { granted, denied }
    }

    /// The folders this guard grants, canonical where they existed when
    /// the guard was made.
    ///
    /// # Examples
    /// ```
    /// use hamnava_tools::PathGuard;
    /// let guard = PathGuard::new(Vec::new(), Vec::new());
    /// assert!(guard.roots().is_empty());
    /// ```
    #[must_use]
    pub fn roots(&self) -> &[PathBuf] {
        &self.granted
    }

    /// A guard limited to `folders`, each of which must be an existing
    /// folder inside this guard (relative ones are relative to the first
    /// root). The deny list carries over. No folders means no narrowing.
    ///
    /// # Errors
    /// The [`ToolsError`] of the first folder that is outside the grant,
    /// denied, missing, or not a folder.
    ///
    /// # Examples
    /// ```
    /// use hamnava_tools::PathGuard;
    /// let dir = tempfile::tempdir().unwrap();
    /// std::fs::create_dir(dir.path().join("Essays")).unwrap();
    /// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
    /// let narrow = guard.narrowed(&["Essays".into()]).unwrap();
    /// assert!(narrow.roots()[0].ends_with("Essays"));
    /// ```
    pub fn narrowed(&self, folders: &[PathBuf]) -> Result<Self, ToolsError> {
        if folders.is_empty() {
            return Ok(self.clone());
        }
        let mut granted = Vec::with_capacity(folders.len());
        for folder in folders {
            let resolved = self.existing(&folder.to_string_lossy())?;
            if !resolved.is_dir() {
                return Err(ToolsError::NotADirectory);
            }
            granted.push(resolved);
        }
        Ok(Self {
            granted,
            denied: self.denied.clone(),
        })
    }

    /// The canonical form of an existing `path` inside the grant.
    ///
    /// # Errors
    /// [`ToolsError::Denied`] for a forbidden form or a protected place,
    /// [`ToolsError::OutsideGrantedFolders`], [`ToolsError::NotFound`],
    /// [`ToolsError::GrantUnavailable`] when the folder it needs is gone.
    ///
    /// # Examples
    /// ```
    /// use hamnava_tools::PathGuard;
    /// let dir = tempfile::tempdir().unwrap();
    /// std::fs::write(dir.path().join("a.txt"), "hi").unwrap();
    /// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
    /// assert!(guard.existing("a.txt").unwrap().ends_with("a.txt"));
    /// assert!(guard.existing("../a.txt").is_err());
    /// ```
    pub fn existing(&self, path: &str) -> Result<PathBuf, ToolsError> {
        check_form(path)?;
        let roots = self.resolved_roots();
        let joined = joined(&roots, path)?;
        match std::fs::canonicalize(&joined) {
            Ok(canonical) => self.admit(&roots, canonical),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // Say "not found" only for a place inside the grant.
                self.admit(&roots, nearest_existing(&joined)?)?;
                Err(ToolsError::NotFound)
            }
            Err(error) => Err(ToolsError::Io(error)),
        }
    }

    /// Where a new file or folder at `path` would go: its parent must exist
    /// inside the grant and nothing may exist at `path` yet.
    ///
    /// # Errors
    /// As [`Self::existing`] for the parent, and
    /// [`ToolsError::AlreadyExists`] when `path` is taken.
    ///
    /// # Examples
    /// ```
    /// use hamnava_tools::PathGuard;
    /// let dir = tempfile::tempdir().unwrap();
    /// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
    /// assert!(guard.creatable("new.txt").unwrap().ends_with("new.txt"));
    /// assert!(guard.creatable("missing/new.txt").is_err());
    /// ```
    pub fn creatable(&self, path: &str) -> Result<PathBuf, ToolsError> {
        check_form(path)?;
        let roots = self.resolved_roots();
        let joined = joined(&roots, path)?;
        let name = match joined.components().next_back() {
            Some(Component::Normal(name)) => name.to_os_string(),
            _ => return Err(ToolsError::Denied),
        };
        let parent = joined.parent().ok_or(ToolsError::Denied)?;
        let parent = match std::fs::canonicalize(parent) {
            Ok(parent) => self.admit(&roots, parent)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.admit(&roots, nearest_existing(parent)?)?;
                return Err(ToolsError::NotFound);
            }
            Err(error) => return Err(ToolsError::Io(error)),
        };
        if !parent.is_dir() {
            return Err(ToolsError::NotADirectory);
        }
        let target = parent.join(name);
        if std::fs::symlink_metadata(&target).is_ok() {
            return Err(ToolsError::AlreadyExists);
        }
        if self.is_denied(&target) {
            return Err(ToolsError::Denied);
        }
        Ok(target)
    }

    /// Each granted folder in canonical form, or the error saying it is gone.
    fn resolved_roots(&self) -> Vec<Result<PathBuf, ToolsError>> {
        self.granted
            .iter()
            .map(|root| {
                std::fs::canonicalize(root).map_err(|_| ToolsError::GrantUnavailable {
                    folder: shown(root),
                })
            })
            .collect()
    }

    /// `canonical` if it lies inside an available root and outside the deny
    /// list. A path outside every available root is blamed on a missing
    /// root when one is missing, since it may have lived there.
    fn admit(
        &self,
        roots: &[Result<PathBuf, ToolsError>],
        canonical: PathBuf,
    ) -> Result<PathBuf, ToolsError> {
        let inside = roots
            .iter()
            .filter_map(|root| root.as_ref().ok())
            .any(|root| canonical.starts_with(root));
        if !inside {
            return Err(roots
                .iter()
                .find_map(|root| match root {
                    Err(ToolsError::GrantUnavailable { folder }) => {
                        Some(ToolsError::GrantUnavailable {
                            folder: folder.clone(),
                        })
                    }
                    _ => None,
                })
                .unwrap_or(ToolsError::OutsideGrantedFolders));
        }
        if self.is_denied(&canonical) {
            return Err(ToolsError::Denied);
        }
        Ok(canonical)
    }

    fn is_denied(&self, path: &Path) -> bool {
        self.denied.iter().any(|denied| {
            std::fs::canonicalize(denied).map_or_else(
                |_| path.starts_with(denied),
                |canonical| path.starts_with(canonical),
            )
        })
    }
}

/// `path` joined to the first root when relative, as is when absolute.
fn joined(roots: &[Result<PathBuf, ToolsError>], path: &str) -> Result<PathBuf, ToolsError> {
    let given = Path::new(path);
    if given.is_absolute() {
        return Ok(given.to_path_buf());
    }
    match roots.first() {
        Some(Ok(root)) => Ok(root.join(given)),
        Some(Err(ToolsError::GrantUnavailable { folder })) => Err(ToolsError::GrantUnavailable {
            folder: folder.clone(),
        }),
        _ => Err(ToolsError::OutsideGrantedFolders),
    }
}

/// `path` as a person would write it: without the `\\?\` prefix Windows
/// canonical paths carry.
#[must_use]
pub(crate) fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| text.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or(text)
}

/// The canonical form of the closest ancestor of `path` that exists.
fn nearest_existing(path: &Path) -> Result<PathBuf, ToolsError> {
    path.ancestors()
        .skip(1)
        .find_map(|ancestor| std::fs::canonicalize(ancestor).ok())
        .ok_or(ToolsError::OutsideGrantedFolders)
}

/// Refuses forms that could mean something other than they look before the
/// disk is touched: an alternate data stream (`a.txt:secret`), a component
/// ending in a dot or space (Windows strips them), a reserved device name.
fn check_form(path: &str) -> Result<(), ToolsError> {
    if path.is_empty() || path.contains('\0') {
        return Err(ToolsError::Denied);
    }
    // A leading prefix (`C:`, `\\?\C:`, `\\server\share`) is the OS's to
    // parse; only the named components after it are checked here.
    for component in Path::new(path).components() {
        let Component::Normal(component) = component else {
            continue;
        };
        let component = component.to_string_lossy();
        if component.contains(':') {
            return Err(ToolsError::Denied);
        }
        if component.ends_with('.') || component.ends_with(' ') {
            return Err(ToolsError::Denied);
        }
        let stem = component.split('.').next().unwrap_or_default().trim();
        if RESERVED_NAMES
            .iter()
            .any(|name| stem.eq_ignore_ascii_case(name))
        {
            return Err(ToolsError::Denied);
        }
    }
    Ok(())
}

/// Protected folders no grant can open: credentials, cloud keys, password
/// stores and browser profiles. Hamnava's own config and data folders are
/// added by the caller, which owns those paths.
///
/// # Examples
/// ```
/// let denied = hamnava_tools::default_denied();
/// assert!(denied.iter().any(|path| path.ends_with(".ssh")));
/// ```
#[must_use]
pub fn default_denied() -> Vec<PathBuf> {
    let env = |key: &str| std::env::var_os(key).map(PathBuf::from);
    let home = if cfg!(windows) {
        env("USERPROFILE").or_else(|| env("HOME"))
    } else {
        env("HOME")
    }
    .unwrap_or_else(|| PathBuf::from("."));
    let mut denied: Vec<PathBuf> = [
        ".ssh",
        ".aws",
        ".azure",
        ".config/gcloud",
        ".gnupg",
        ".kube",
        ".docker",
        ".password-store",
    ]
    .iter()
    .map(|dir| home.join(dir))
    .collect();
    if cfg!(windows) {
        let roaming = env("APPDATA").unwrap_or_else(|| home.join("AppData/Roaming"));
        let local = env("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData/Local"));
        denied.extend([
            roaming.join("Microsoft/Credentials"),
            roaming.join("Microsoft/Protect"),
            roaming.join("Microsoft/Crypto"),
            local.join("Microsoft/Credentials"),
            local.join("Microsoft/Vault"),
            local.join("Google/Chrome/User Data"),
            local.join("Microsoft/Edge/User Data"),
            local.join("BraveSoftware/Brave-Browser/User Data"),
            roaming.join("Mozilla/Firefox"),
        ]);
    } else if cfg!(target_os = "macos") {
        let support = home.join("Library/Application Support");
        denied.extend([
            home.join("Library/Keychains"),
            support.join("Google/Chrome"),
            support.join("Microsoft Edge"),
            support.join("BraveSoftware"),
            support.join("Firefox"),
        ]);
    } else {
        denied.extend([
            home.join(".local/share/keyrings"),
            home.join(".config/google-chrome"),
            home.join(".config/chromium"),
            home.join(".config/microsoft-edge"),
            home.join(".config/BraveSoftware"),
            home.join(".mozilla"),
        ]);
    }
    denied
}

#[cfg(test)]
mod tests;
