//! The one error type of the crate. Every `Display` text is a full sentence
//! the model can pass on to the user as it is.

/// Why a file, document or web operation was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum ToolsError {
    /// The path resolves outside every folder the user granted.
    #[error("That path is outside the folders Hamnava may use.")]
    OutsideGrantedFolders,
    /// The path is in a protected place (credentials, browser profiles,
    /// Hamnava's own data) or uses a form that is never allowed.
    #[error("That path is protected, so Hamnava will not touch it.")]
    Denied,
    /// Nothing exists at the path.
    #[error("Nothing exists at that path.")]
    NotFound,
    /// Something already exists where a new file was to go.
    #[error("Something already exists at that path.")]
    AlreadyExists,
    /// The path is a folder, not a file.
    #[error("That path is a folder, not a file.")]
    NotAFile,
    /// The path is a file, not a folder.
    #[error("That path is a file, not a folder.")]
    NotADirectory,
    /// The content is over a size limit.
    #[error("That is too large; the limit is {limit} bytes.")]
    TooLarge {
        /// The limit, in bytes.
        limit: u64,
    },
    /// The file is not text Hamnava can read.
    #[error("That file is not text Hamnava can read.")]
    NotText,
    /// A granted folder no longer exists (deleted, renamed or unplugged).
    #[error("The folder {folder} is not available any more; it may have been moved, deleted or unplugged.")]
    GrantUnavailable {
        /// The folder as the user granted it.
        folder: String,
    },
    /// A web address was refused; the text says why.
    #[error("That web address was refused: {0}")]
    UrlRefused(String),
    /// A web request took too long.
    #[error("The website took too long to answer.")]
    Timeout,
    /// A web server answered with an error status.
    #[error("The website answered with error {0}.")]
    Http(u16),
    /// The operation or format is not supported; the text says why.
    #[error("{0}")]
    Unsupported(String),
    /// The operating system refused the operation.
    #[error("The operation failed: {0}")]
    Io(#[from] std::io::Error),
}
