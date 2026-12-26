//! Confined file operations: list, read, find, write, edit, move and send
//! to the recycle bin. Every path goes through a [`PathGuard`]; blocking
//! disk work runs on tokio's blocking pool.

use std::path::{Path, PathBuf};

use crate::error::ToolsError;
use crate::paths::{shown, PathGuard};

/// The most entries [`list_dir`] returns.
pub const MAX_DIR_ENTRIES: usize = 500;
/// Characters in one page of [`read_file`].
pub const PAGE_CHARS: usize = 3500;
/// The largest file [`read_file`] reads, and [`find_files`] searches inside.
pub const MAX_READ_BYTES: u64 = 5 * 1024 * 1024;
/// The most paths [`find_files`] returns.
pub const MAX_FIND_RESULTS: usize = 100;
/// The most files and folders [`find_files`] looks at before it stops.
pub const MAX_FIND_VISITED: usize = 20_000;
/// The largest content [`write_new`], [`overwrite`] and [`edit`] write.
pub const MAX_WRITE_BYTES: u64 = 2 * 1024 * 1024;

/// One entry of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// The file or folder name.
    pub name: String,
    /// Whether the entry is a folder.
    pub is_dir: bool,
    /// The size in bytes; 0 for a folder.
    pub size: u64,
}

/// One page of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The text of this page.
    pub text: String,
    /// Where the next page starts, in characters; `None` on the last page.
    pub next_offset: Option<usize>,
    /// The length of the whole text, in characters.
    pub total_chars: usize,
}

impl Page {
    /// The page of `text` that starts at character `offset`. Splits only
    /// between characters; an offset past the end gives an empty last page.
    ///
    /// # Examples
    /// ```
    /// use hamnava_tools::files::{Page, PAGE_CHARS};
    /// let page = Page::of("héllo", 1);
    /// assert_eq!(page.text, "éllo");
    /// assert_eq!(page.next_offset, None);
    /// assert!(Page::of(&"a".repeat(PAGE_CHARS + 1), 0).next_offset.is_some());
    /// ```
    #[must_use]
    pub fn of(text: &str, offset: usize) -> Self {
        let total_chars = text.chars().count();
        let page: String = text.chars().skip(offset).take(PAGE_CHARS).collect();
        let end = offset.saturating_add(PAGE_CHARS);
        Self {
            text: page,
            next_offset: (end < total_chars).then_some(end),
            total_chars,
        }
    }
}

/// How a text file was stored, so an edit writes it back the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.as_bytes().to_vec(),
            Self::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat(),
            Self::Utf16Le => [0xFF, 0xFE]
                .into_iter()
                .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
                .collect(),
            Self::Utf16Be => [0xFE, 0xFF]
                .into_iter()
                .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
                .collect(),
        }
    }
}

/// The text of `bytes`: UTF-8 (a BOM is dropped) or UTF-16 with a BOM.
/// Anything else, or text holding a NUL, is not text.
fn decode(bytes: &[u8]) -> Result<(String, Encoding), ToolsError> {
    let (text, encoding) = if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        (utf8(rest)?, Encoding::Utf8Bom)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (utf16(rest, u16::from_le_bytes)?, Encoding::Utf16Le)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        (utf16(rest, u16::from_be_bytes)?, Encoding::Utf16Be)
    } else {
        (utf8(bytes)?, Encoding::Utf8)
    };
    if text.contains('\0') {
        return Err(ToolsError::NotText);
    }
    Ok((text, encoding))
}

fn utf8(bytes: &[u8]) -> Result<String, ToolsError> {
    String::from_utf8(bytes.to_vec()).map_err(|_| ToolsError::NotText)
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> Result<String, ToolsError> {
    let pairs = bytes.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err(ToolsError::NotText);
    }
    char::decode_utf16(pairs.map(|pair| unit([pair[0], pair[1]])))
        .collect::<Result<String, _>>()
        .map_err(|_| ToolsError::NotText)
}

/// Runs blocking disk work on tokio's blocking pool and waits for it.
pub(crate) async fn blocking<T, F>(work: F) -> Result<T, ToolsError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ToolsError> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| ToolsError::Io(std::io::Error::other(error)))?
}

/// An I/O error as a [`ToolsError`], with "not found" made specific.
fn io(error: std::io::Error) -> ToolsError {
    match error.kind() {
        std::io::ErrorKind::NotFound => ToolsError::NotFound,
        std::io::ErrorKind::AlreadyExists => ToolsError::AlreadyExists,
        _ => ToolsError::Io(error),
    }
}

/// The text file at `path` (already inside the guard), with its encoding.
fn read_text(path: &Path) -> Result<(String, Encoding), ToolsError> {
    let meta = std::fs::metadata(path).map_err(io)?;
    if meta.is_dir() {
        return Err(ToolsError::NotAFile);
    }
    if meta.len() > MAX_READ_BYTES {
        return Err(ToolsError::TooLarge {
            limit: MAX_READ_BYTES,
        });
    }
    decode(&std::fs::read(path).map_err(io)?)
}

/// Refuses content over [`MAX_WRITE_BYTES`].
fn check_size(bytes: &[u8]) -> Result<(), ToolsError> {
    if u64::try_from(bytes.len()).map_or(true, |len| len > MAX_WRITE_BYTES) {
        return Err(ToolsError::TooLarge {
            limit: MAX_WRITE_BYTES,
        });
    }
    Ok(())
}

/// Writes `bytes` to a new temporary file beside `target` and returns it.
fn temp_beside(target: &Path, bytes: &[u8]) -> Result<PathBuf, ToolsError> {
    use std::io::Write as _;
    let folder = target.parent().ok_or(ToolsError::Denied)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let temp = folder.join(format!(".hamnava-{}-{stamp}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(io)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written {
        let _ = std::fs::remove_file(&temp);
        return Err(ToolsError::Io(error));
    }
    Ok(temp)
}

/// Replaces `target` with `bytes` through a temporary file and a rename,
/// so a reader never sees half a file.
fn replace(target: &Path, bytes: &[u8]) -> Result<(), ToolsError> {
    let temp = temp_beside(target, bytes)?;
    std::fs::rename(&temp, target).map_err(|error| {
        let _ = std::fs::remove_file(&temp);
        ToolsError::Io(error)
    })
}

/// Refuses to move or trash a granted folder itself.
fn not_a_root(guard: &PathGuard, path: &Path) -> Result<(), ToolsError> {
    if guard.roots().iter().any(|root| root == path) {
        return Err(ToolsError::Denied);
    }
    Ok(())
}

/// The entries of the folder at `path`, sorted by name, at most
/// [`MAX_DIR_ENTRIES`].
///
/// # Errors
/// The guard's refusals, [`ToolsError::NotADirectory`] for a file, or
/// [`ToolsError::Io`].
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{files::list_dir, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// std::fs::write(dir.path().join("a.txt"), "hi").unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// let entries = list_dir(&guard, ".").await.unwrap();
/// assert_eq!(entries[0].name, "a.txt");
/// # });
/// ```
pub async fn list_dir(guard: &PathGuard, path: &str) -> Result<Vec<DirEntry>, ToolsError> {
    let folder = guard.existing(path)?;
    blocking(move || {
        if !folder.is_dir() {
            return Err(ToolsError::NotADirectory);
        }
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&folder).map_err(io)? {
            let entry = entry.map_err(io)?;
            let meta = entry.metadata().map_err(io)?;
            entries.push(DirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_dir: meta.is_dir(),
                size: if meta.is_dir() { 0 } else { meta.len() },
            });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        entries.truncate(MAX_DIR_ENTRIES);
        Ok(entries)
    })
    .await
}

/// The page of the text file at `path` that starts at character `offset`.
///
/// # Errors
/// The guard's refusals, [`ToolsError::NotAFile`],
/// [`ToolsError::TooLarge`] past [`MAX_READ_BYTES`], [`ToolsError::NotText`]
/// for anything but UTF-8 or UTF-16 with a BOM.
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{files::read_file, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// std::fs::write(dir.path().join("a.txt"), "hello").unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// let page = read_file(&guard, "a.txt", 0).await.unwrap();
/// assert_eq!((page.text.as_str(), page.next_offset), ("hello", None));
/// # });
/// ```
pub async fn read_file(guard: &PathGuard, path: &str, offset: usize) -> Result<Page, ToolsError> {
    let file = guard.existing(path)?;
    blocking(move || {
        let (text, _) = read_text(&file)?;
        Ok(Page::of(&text, offset))
    })
    .await
}

/// Files under `root` whose name and/or text contain `name` / `text`.
///
/// Matching ignores case. Paths are relative to the first granted folder
/// with `/` separators, sorted, at most [`MAX_FIND_RESULTS`]. The text
/// search skips files that are not text or are over [`MAX_READ_BYTES`].
///
/// # Errors
/// The guard's refusals for `root`, or [`ToolsError::NotADirectory`].
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{files::find_files, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// std::fs::write(dir.path().join("Notes.txt"), "alpha").unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// let found = find_files(&guard, ".", Some("notes"), Some("ALPHA")).await.unwrap();
/// assert_eq!(found, ["Notes.txt"]);
/// # });
/// ```
pub async fn find_files(
    guard: &PathGuard,
    root: &str,
    name: Option<&str>,
    text: Option<&str>,
) -> Result<Vec<String>, ToolsError> {
    let start = guard.existing(root)?;
    let guard = guard.clone();
    let name = name.map(str::to_lowercase);
    let text = text.map(str::to_lowercase);
    blocking(move || {
        if !start.is_dir() {
            return Err(ToolsError::NotADirectory);
        }
        let base = guard.roots().first().cloned().unwrap_or_default();
        let mut found = Vec::new();
        let mut folders = vec![start];
        let mut visited = 0_usize;
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                visited += 1;
                if visited > MAX_FIND_VISITED {
                    folders.clear();
                    break;
                }
                let path = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_symlink() {
                    // Followed only if it stays inside the grant.
                    match guard.existing(&path.to_string_lossy()) {
                        Ok(target) if target.is_dir() => folders.push(target),
                        Ok(target) if matches(&target, name.as_deref(), text.as_deref()) => {
                            found.push(relative(&base, &target));
                        }
                        _ => {}
                    }
                } else if kind.is_dir() {
                    if guard.existing(&path.to_string_lossy()).is_ok() {
                        folders.push(path);
                    }
                } else if matches(&path, name.as_deref(), text.as_deref()) {
                    found.push(relative(&base, &path));
                }
            }
        }
        found.sort();
        found.dedup();
        found.truncate(MAX_FIND_RESULTS);
        Ok(found)
    })
    .await
}

/// Whether the file at `path` matches the lower-cased name and text needles.
fn matches(path: &Path, name: Option<&str>, text: Option<&str>) -> bool {
    if let Some(name) = name {
        let file_name = path
            .file_name()
            .map(|file_name| file_name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !file_name.contains(name) {
            return false;
        }
    }
    text.map_or(true, |text| {
        read_text(path).is_ok_and(|(content, _)| content.to_lowercase().contains(text))
    })
}

/// `path` relative to `base` with `/` separators, or in full when outside.
fn relative(base: &Path, path: &Path) -> String {
    path.strip_prefix(base).map_or_else(
        |_| shown(path),
        |rest| {
            rest.components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        },
    )
}

/// Creates the file at `path` with `content`; nothing may exist there yet.
///
/// # Errors
/// The guard's refusals, [`ToolsError::AlreadyExists`],
/// [`ToolsError::TooLarge`] past [`MAX_WRITE_BYTES`], or [`ToolsError::Io`].
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{files::write_new, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// let path = write_new(&guard, "new.txt", "hi").await.unwrap();
/// assert_eq!(std::fs::read_to_string(path).unwrap(), "hi");
/// assert!(write_new(&guard, "new.txt", "again").await.is_err());
/// # });
/// ```
pub async fn write_new(
    guard: &PathGuard,
    path: &str,
    content: &str,
) -> Result<PathBuf, ToolsError> {
    check_size(content.as_bytes())?;
    write_bytes_new(guard, path, content.as_bytes().to_vec()).await
}

/// Creates the file at `path` with `bytes`, which the caller has capped.
pub(crate) async fn write_bytes_new(
    guard: &PathGuard,
    path: &str,
    bytes: Vec<u8>,
) -> Result<PathBuf, ToolsError> {
    let target = guard.creatable(path)?;
    blocking(move || {
        // Claim the name first so a file that appears meanwhile is not lost.
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(io)?;
        if let Err(error) = replace(&target, &bytes) {
            let _ = std::fs::remove_file(&target);
            return Err(error);
        }
        Ok(target)
    })
    .await
}

/// Replaces the content of the existing file at `path`.
///
/// # Errors
/// The guard's refusals, [`ToolsError::NotFound`], [`ToolsError::NotAFile`],
/// [`ToolsError::TooLarge`] past [`MAX_WRITE_BYTES`], or [`ToolsError::Io`].
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{files::overwrite, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// std::fs::write(dir.path().join("a.txt"), "old").unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// let path = overwrite(&guard, "a.txt", "new").await.unwrap();
/// assert_eq!(std::fs::read_to_string(path).unwrap(), "new");
/// # });
/// ```
pub async fn overwrite(
    guard: &PathGuard,
    path: &str,
    content: &str,
) -> Result<PathBuf, ToolsError> {
    check_size(content.as_bytes())?;
    replace_bytes(guard, path, content.as_bytes().to_vec()).await
}

/// Replaces the content of the existing file at `path` with `bytes`,
/// which the caller has capped.
pub(crate) async fn replace_bytes(
    guard: &PathGuard,
    path: &str,
    bytes: Vec<u8>,
) -> Result<PathBuf, ToolsError> {
    let target = guard.existing(path)?;
    blocking(move || {
        if target.is_dir() {
            return Err(ToolsError::NotAFile);
        }
        replace(&target, &bytes)?;
        Ok(target)
    })
    .await
}

/// Replaces the one occurrence of `old` in the text file at `path` with
/// `new`, keeping the file's encoding.
///
/// # Errors
/// The guard's and [`read_file`]'s refusals; [`ToolsError::Unsupported`]
/// when `old` is empty or does not occur exactly once (the file is left
/// as it was); [`ToolsError::TooLarge`] when the result is too big.
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{files::edit, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// std::fs::write(dir.path().join("a.txt"), "one two").unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// let path = edit(&guard, "a.txt", "two", "2").await.unwrap();
/// assert_eq!(std::fs::read_to_string(path).unwrap(), "one 2");
/// # });
/// ```
pub async fn edit(
    guard: &PathGuard,
    path: &str,
    old: &str,
    new: &str,
) -> Result<PathBuf, ToolsError> {
    if old.is_empty() {
        return Err(ToolsError::Unsupported(
            "The text to replace is empty; say which text to change.".to_owned(),
        ));
    }
    let target = guard.existing(path)?;
    let old = old.to_owned();
    let new = new.to_owned();
    blocking(move || {
        let (text, encoding) = read_text(&target)?;
        match text.matches(old.as_str()).count() {
            1 => {}
            0 => {
                return Err(ToolsError::Unsupported(
                    "The text to replace does not appear in the file; nothing was changed."
                        .to_owned(),
                ))
            }
            _ => {
                return Err(ToolsError::Unsupported(
                    "The text to replace appears more than once; include more of the \
                     surrounding text so it is unique. Nothing was changed."
                        .to_owned(),
                ))
            }
        }
        let bytes = encoding.encode(&text.replacen(old.as_str(), &new, 1));
        check_size(&bytes)?;
        replace(&target, &bytes)?;
        Ok(target)
    })
    .await
}

/// Moves or renames `from` to `to`; nothing may exist at `to` yet.
///
/// # Errors
/// The guard's refusals for either path, [`ToolsError::AlreadyExists`],
/// [`ToolsError::Denied`] for a granted folder itself, or
/// [`ToolsError::Io`] (for example across drives).
///
/// # Examples
/// ```
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{files::move_path, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// std::fs::write(dir.path().join("a.txt"), "x").unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// assert!(move_path(&guard, "a.txt", "b.txt").await.unwrap().ends_with("b.txt"));
/// # });
/// ```
pub async fn move_path(guard: &PathGuard, from: &str, to: &str) -> Result<PathBuf, ToolsError> {
    let source = guard.existing(from)?;
    not_a_root(guard, &source)?;
    let target = guard.creatable(to)?;
    blocking(move || {
        std::fs::rename(&source, &target).map_err(io)?;
        Ok(target)
    })
    .await
}

/// Moves the file or folder at `path` to the system's recycle bin.
///
/// # Errors
/// The guard's refusals, [`ToolsError::Denied`] for a granted folder
/// itself, or [`ToolsError::Unsupported`] when the system refuses.
///
/// # Examples
/// ```no_run
/// # tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
/// use hamnava_tools::{files::trash, PathGuard};
/// let dir = tempfile::tempdir().unwrap();
/// std::fs::write(dir.path().join("old.txt"), "x").unwrap();
/// let guard = PathGuard::new(vec![dir.path().to_path_buf()], Vec::new());
/// trash(&guard, "old.txt").await.unwrap();
/// # });
/// ```
pub async fn trash(guard: &PathGuard, path: &str) -> Result<(), ToolsError> {
    let target = guard.existing(path)?;
    not_a_root(guard, &target)?;
    blocking(move || {
        // The recycle bin wants the path as people write it.
        trash::delete(shown(&target)).map_err(|error| {
            ToolsError::Unsupported(format!(
                "The system would not move that to the recycle bin: {error}."
            ))
        })
    })
    .await
}

#[cfg(test)]
mod tests;
