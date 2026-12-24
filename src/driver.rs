//! The filesystem driver interface: what a storage backend implements to become a disk.
//!
//! [`DiskDriver`] is object-safe, so a [`Disk`](crate::Disk) holds any driver as
//! `Arc<dyn DiskDriver>`. The crate ships one driver, [`OpendalDriver`](crate::OpendalDriver),
//! which covers every Apache OpenDAL service. Another crate can add its own, for example a
//! hand-written Azure or Google Drive client, and register it with
//! [`OpendalStorageServiceProvider::driver`](crate::OpendalStorageServiceProvider::driver).
//!
//! The shape follows `laravel::storage`'s internal store dispatch (read with an optional range,
//! streamed write, metadata, delete, list, directories, native copy/rename, public and signed
//! URLs), so the same trait can back a `DiskConfig::Custom` disk in Laravel Rust once core opens
//! one. Paths reach a driver already normalized: relative, `/`-separated, with no `.`, `..`,
//! leading `/` or empty segments. The empty path is the disk's root.

use std::fmt;
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{Stream, StreamExt};
use laravel::{Error, Result};

use crate::error::NotFound;

/// A file's contents, in chunks. A read that fails partway yields an error.
pub type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes>> + Send + 'static>>;
/// File or directory paths, relative to the disk's root.
pub type EntryStream = Pin<Box<dyn Stream<Item = Result<String>> + Send + 'static>>;

/// A file's size, MIME type, modification time and ETag.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Metadata {
    /// Size in bytes.
    pub size: u64,
    /// MIME type, when the service records one.
    pub content_type: Option<String>,
    /// Last modification time, when the service reports one.
    pub last_modified: Option<SystemTime>,
    /// The service's ETag, when it has one.
    pub etag: Option<String>,
}

impl Metadata {
    /// Metadata for a file of `size` bytes. Add the rest with the builder methods.
    #[must_use]
    pub fn new(size: u64) -> Self {
        Self {
            size,
            ..Self::default()
        }
    }

    /// Sets the MIME type.
    #[must_use]
    pub fn content_type(mut self, value: impl Into<String>) -> Self {
        self.content_type = Some(value.into());
        self
    }

    /// Sets the modification time.
    #[must_use]
    pub fn last_modified(mut self, value: SystemTime) -> Self {
        self.last_modified = Some(value);
        self
    }

    /// Sets the ETag.
    #[must_use]
    pub fn etag(mut self, value: impl Into<String>) -> Self {
        self.etag = Some(value.into());
        self
    }
}

/// An open file: its metadata and a stream of its contents (or of the requested range).
#[non_exhaustive]
pub struct ReadFile {
    /// The file's metadata. `size` is the whole file's size, even for a range read.
    pub metadata: Metadata,
    /// The contents.
    pub stream: ByteStream,
}

impl ReadFile {
    /// An open file, for drivers to return.
    #[must_use]
    pub fn new(metadata: Metadata, stream: ByteStream) -> Self {
        Self { metadata, stream }
    }
}

impl fmt::Debug for ReadFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadFile")
            .field("metadata", &self.metadata)
            .finish_non_exhaustive()
    }
}

/// A byte range to read: `length` bytes from `start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    /// The first byte.
    pub start: u64,
    /// How many bytes.
    pub length: u64,
}

/// Options for a write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WriteOptions {
    /// The MIME type to store. [`Disk`](crate::Disk) guesses one from the file extension when
    /// this is `None`.
    pub content_type: Option<String>,
    /// Fail instead of overwriting an existing file, on services that support it.
    pub if_not_exists: bool,
}

impl WriteOptions {
    /// Sets the MIME type.
    #[must_use]
    pub fn content_type(mut self, value: impl Into<String>) -> Self {
        self.content_type = Some(value.into());
        self
    }

    /// Refuses to overwrite an existing file.
    #[must_use]
    pub fn if_not_exists(mut self) -> Self {
        self.if_not_exists = true;
        self
    }
}

/// What a signed URL lets its holder do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Signing<'a> {
    /// Download the file, optionally overriding the response's headers.
    Download {
        /// `Content-Type` of the response.
        content_type: Option<&'a str>,
        /// `Content-Disposition` of the response, such as `attachment; filename="a.pdf"`.
        disposition: Option<&'a str>,
    },
    /// Upload the file with `PUT`.
    Upload {
        /// The `Content-Type` the uploader must send.
        content_type: Option<&'a str>,
    },
}

/// A presigned HTTP request.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SignedRequest {
    /// The method to send.
    pub method: http::Method,
    /// The signed URL.
    pub url: String,
    /// Headers the request must carry, which the signature covers.
    pub headers: http::HeaderMap,
}

impl SignedRequest {
    /// A signed request, for drivers to return.
    #[must_use]
    pub fn new(method: http::Method, url: impl Into<String>, headers: http::HeaderMap) -> Self {
        Self {
            method,
            url: url.into(),
            headers,
        }
    }
}

/// A storage backend. Implement the six required methods; the rest have working defaults that a
/// driver overrides when its service can do better (a native copy, a batch delete, presigning).
///
/// Errors: a missing file fails [`read`](Self::read) and [`metadata`](Self::metadata) with
/// [`NotFound`]. [`delete`](Self::delete) of a missing file succeeds.
pub trait DiskDriver: fmt::Debug + Send + Sync + 'static {
    /// Opens a file, or the `range` of it, for streaming.
    fn read<'a>(
        &'a self,
        path: &'a str,
        range: Option<ByteRange>,
    ) -> BoxFuture<'a, Result<ReadFile>>;

    /// Writes a file from a stream, replacing any file at `path`. A failed write leaves no
    /// partial file where the service allows.
    fn write<'a>(
        &'a self,
        path: &'a str,
        contents: ByteStream,
        options: WriteOptions,
    ) -> BoxFuture<'a, Result<()>>;

    /// A file's metadata.
    fn metadata<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Metadata>>;

    /// Deletes a file. Succeeds when the file is already gone.
    fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<()>>;

    /// Lists the files (or, with `directories`, the directories) in `directory`, and with
    /// `recursive` in every directory below it. Paths are relative to the disk's root and carry
    /// no trailing `/`.
    fn list(&self, directory: &str, recursive: bool, directories: bool) -> EntryStream;

    /// Deletes a directory and everything in it.
    fn delete_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<()>>;

    /// Whether a file exists. Defaults to [`metadata`](Self::metadata).
    fn exists<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            match self.metadata(path).await {
                Ok(_) => Ok(true),
                Err(error) if error.is::<NotFound>() => Ok(false),
                Err(error) => Err(error),
            }
        })
    }

    /// Deletes several files and returns the ones that failed. Defaults to one
    /// [`delete`](Self::delete) at a time.
    fn delete_many<'a>(&'a self, paths: &'a [String]) -> BoxFuture<'a, Vec<(String, Error)>> {
        Box::pin(async move {
            let mut failed = Vec::new();
            for path in paths {
                if let Err(error) = self.delete(path).await {
                    failed.push((path.clone(), error));
                }
            }
            failed
        })
    }

    /// Creates a directory. Defaults to nothing, which is right for object stores, where
    /// directories exist while files are in them.
    fn make_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<()>> {
        let _ = path;
        Box::pin(async { Ok(()) })
    }

    /// Whether a directory exists. Defaults to listing it.
    fn directory_exists<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            if path.is_empty() {
                return Ok(true);
            }
            let mut files = self.list(path, true, false);
            if files.next().await.transpose()?.is_some() {
                return Ok(true);
            }
            let mut directories = self.list(path, false, true);
            Ok(directories.next().await.transpose()?.is_some())
        })
    }

    /// Copies a file on the service's side and returns `true`, or returns `false` when the
    /// service can't, so the caller streams the bytes. Defaults to `false`.
    fn copy<'a>(&'a self, from: &'a str, to: &'a str) -> BoxFuture<'a, Result<bool>> {
        let _ = (from, to);
        Box::pin(async { Ok(false) })
    }

    /// Renames a file on the service's side, as [`copy`](Self::copy) does. Defaults to `false`.
    fn rename<'a>(&'a self, from: &'a str, to: &'a str) -> BoxFuture<'a, Result<bool>> {
        let _ = (from, to);
        Box::pin(async { Ok(false) })
    }

    /// The public URL of a file, or `None` when the disk has no public base URL.
    ///
    /// # Errors
    ///
    /// When the URL can't be built.
    fn public_url(&self, path: &str) -> Result<Option<String>> {
        let _ = path;
        Ok(None)
    }

    /// Presigns a request, or returns `None` when the service can't. Defaults to `None`.
    fn sign<'a>(
        &'a self,
        path: &'a str,
        expires_in: Duration,
        signing: Signing<'a>,
    ) -> BoxFuture<'a, Result<Option<SignedRequest>>> {
        let _ = (path, expires_in, signing);
        Box::pin(async { Ok(None) })
    }
}
