//! Errors. Every operation returns [`laravel::Result`]; check the kind with
//! `error.is::<NotFound>()`, as you would with `laravel::storage`.

/// The file doesn't exist.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{path}` doesn't exist on the disk")]
pub struct NotFound {
    /// The path, relative to the disk's root.
    pub path: String,
}

impl NotFound {
    /// A missing file at `path`, for drivers to return.
    #[must_use]
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into() }
    }
}

/// The path is absolute, climbs out with `..`, or has a backslash or a control character.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid storage path {path:?}: {reason}")]
pub struct InvalidPath {
    /// The path as given.
    pub path: String,
    /// Why it was refused.
    pub reason: &'static str,
}

/// The file is larger than the limit given to [`Disk::get_with_limit`](crate::Disk::get_with_limit).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{path}` is larger than {limit} bytes")]
pub struct TooLarge {
    /// The path.
    pub path: String,
    /// The limit, in bytes.
    pub limit: u64,
}

/// The disk's driver can't do this, such as signing a URL on a service without presigning.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Unsupported(pub String);
