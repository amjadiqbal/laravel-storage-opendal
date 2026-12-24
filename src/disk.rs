//! [`Disk`]: Laravel's storage API over any [`DiskDriver`].

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use bytes::{Bytes, BytesMut};
use futures_util::{Stream, StreamExt, TryStreamExt, stream};
use laravel::Result;

use crate::driver::{
    ByteRange, ByteStream, DiskDriver, EntryStream, Metadata, ReadFile, SignedRequest, Signing,
    WriteOptions,
};
use crate::error::{InvalidPath, TooLarge, Unsupported};

/// A named disk with the method names of `laravel::storage::Disk`, backed by any
/// [`DiskDriver`]. Clones are cheap and share the driver.
///
/// ```
/// # async fn example() -> laravel::Result<()> {
/// use laravel_storage_opendal::Disk;
///
/// let disk = Disk::memory("scratch")?;
/// disk.put("reports/may.csv", "name,total\nTaylor,42\n").await?;
/// assert_eq!(disk.get("reports/may.csv").await?, "name,total\nTaylor,42\n");
/// assert_eq!(disk.files("reports").try_collect::<Vec<_>>().await?, ["reports/may.csv"]);
/// # Ok(()) }
/// # use futures_util::TryStreamExt;
/// ```
#[derive(Clone, Debug)]
pub struct Disk {
    name: Arc<str>,
    driver: Arc<dyn DiskDriver>,
}

impl Disk {
    /// A disk named `name` backed by `driver`.
    pub fn new(name: impl Into<Arc<str>>, driver: impl DiskDriver) -> Self {
        Self::from_arc(name, Arc::new(driver))
    }

    /// A disk named `name` backed by a shared driver.
    pub fn from_arc(name: impl Into<Arc<str>>, driver: Arc<dyn DiskDriver>) -> Self {
        Self {
            name: name.into(),
            driver,
        }
    }

    /// An empty in-memory disk, for tests and [`fake`](crate::fake).
    ///
    /// # Errors
    ///
    /// When OpenDAL's memory service can't start, which doesn't happen in practice.
    #[cfg(feature = "services-memory")]
    pub fn memory(name: impl Into<Arc<str>>) -> Result<Self> {
        Ok(Self::new(name, crate::OpendalDriver::memory()?))
    }

    /// The disk's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The driver, to reach a service feature this API doesn't cover.
    #[must_use]
    pub fn driver(&self) -> &Arc<dyn DiskDriver> {
        &self.driver
    }

    // ----- reading -----

    /// Opens a file for streaming.
    ///
    /// # Errors
    ///
    /// [`NotFound`](crate::NotFound), [`InvalidPath`], or the service's error.
    pub async fn read_stream(&self, path: &str) -> Result<ReadFile> {
        let path = normalize(path, false)?;
        self.driver.read(&path, None).await
    }

    /// Opens `length` bytes from `start` for streaming.
    ///
    /// # Errors
    ///
    /// As [`read_stream`](Self::read_stream).
    pub async fn read_range(&self, path: &str, start: u64, length: u64) -> Result<ReadFile> {
        let path = normalize(path, false)?;
        self.driver
            .read(&path, Some(ByteRange { start, length }))
            .await
    }

    /// Reads a whole file into memory.
    ///
    /// # Errors
    ///
    /// As [`read_stream`](Self::read_stream).
    pub async fn get(&self, path: &str) -> Result<Bytes> {
        collect(self.read_stream(path).await?.stream, None, path).await
    }

    /// Reads a whole file, failing with [`TooLarge`] past `limit` bytes without reading the rest.
    ///
    /// # Errors
    ///
    /// [`TooLarge`], or as [`read_stream`](Self::read_stream).
    pub async fn get_with_limit(&self, path: &str, limit: u64) -> Result<Bytes> {
        let file = self.read_stream(path).await?;
        if file.metadata.size > limit {
            return Err(TooLarge {
                path: path.to_owned(),
                limit,
            }
            .into());
        }
        collect(file.stream, Some(limit), path).await
    }

    /// Reads a file and parses it as JSON.
    ///
    /// # Errors
    ///
    /// As [`get`](Self::get), or when the JSON doesn't parse into `T`.
    pub async fn json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        Ok(serde_json::from_slice(&self.get(path).await?)?)
    }

    /// A file's metadata.
    ///
    /// # Errors
    ///
    /// As [`read_stream`](Self::read_stream).
    pub async fn metadata(&self, path: &str) -> Result<Metadata> {
        let path = normalize(path, false)?;
        self.driver.metadata(&path).await
    }

    /// A file's size in bytes.
    ///
    /// # Errors
    ///
    /// As [`metadata`](Self::metadata).
    pub async fn size(&self, path: &str) -> Result<u64> {
        Ok(self.metadata(path).await?.size)
    }

    /// When a file was last modified, if the service says.
    ///
    /// # Errors
    ///
    /// As [`metadata`](Self::metadata).
    pub async fn last_modified(&self, path: &str) -> Result<Option<SystemTime>> {
        Ok(self.metadata(path).await?.last_modified)
    }

    /// A file's MIME type, if the service stores one.
    ///
    /// # Errors
    ///
    /// As [`metadata`](Self::metadata).
    pub async fn mime_type(&self, path: &str) -> Result<Option<String>> {
        Ok(self.metadata(path).await?.content_type)
    }

    /// Whether a file exists.
    ///
    /// # Errors
    ///
    /// [`InvalidPath`], or the service's error.
    pub async fn exists(&self, path: &str) -> Result<bool> {
        let path = normalize(path, false)?;
        self.driver.exists(&path).await
    }

    /// Whether a file is missing.
    ///
    /// # Errors
    ///
    /// As [`exists`](Self::exists).
    pub async fn missing(&self, path: &str) -> Result<bool> {
        Ok(!self.exists(path).await?)
    }

    // ----- writing -----

    /// Writes `contents` to a file, replacing it. The MIME type is guessed from the extension.
    ///
    /// # Errors
    ///
    /// [`InvalidPath`], or the service's error.
    pub async fn put(&self, path: &str, contents: impl Into<Bytes>) -> Result<()> {
        self.put_with(path, contents, WriteOptions::default()).await
    }

    /// Writes `contents` with options, such as a MIME type or "don't overwrite".
    ///
    /// # Errors
    ///
    /// As [`put`](Self::put).
    pub async fn put_with(
        &self,
        path: &str,
        contents: impl Into<Bytes>,
        options: WriteOptions,
    ) -> Result<()> {
        let bytes = contents.into();
        self.write_boxed(
            path,
            Box::pin(stream::once(async move { Ok(bytes) })),
            options,
        )
        .await
    }

    /// Writes a file from a stream, without holding it in memory.
    ///
    /// # Errors
    ///
    /// As [`put`](Self::put), or the stream's first error.
    pub async fn write_stream<S, E>(&self, path: &str, contents: S) -> Result<()>
    where
        S: Stream<Item = std::result::Result<Bytes, E>> + Send + 'static,
        E: Into<laravel::Error> + Send + 'static,
    {
        self.write_boxed(
            path,
            Box::pin(contents.map_err(Into::into)),
            WriteOptions::default(),
        )
        .await
    }

    /// Writes a file from a stream with options.
    ///
    /// # Errors
    ///
    /// As [`write_stream`](Self::write_stream).
    pub async fn write_boxed(
        &self,
        path: &str,
        contents: ByteStream,
        mut options: WriteOptions,
    ) -> Result<()> {
        let path = normalize(path, false)?;
        if options.content_type.is_none() {
            options.content_type = mime_guess::from_path(&path)
                .first()
                .map(|mime| mime.essence_str().to_owned());
        }
        self.driver.write(&path, contents, options).await
    }

    /// Uploads a local file as `path`.
    ///
    /// # Errors
    ///
    /// When the file can't be opened, or as [`put`](Self::put).
    pub async fn put_file(&self, path: &str, file: impl AsRef<std::path::Path>) -> Result<()> {
        let file = tokio::fs::File::open(file.as_ref()).await?;
        self.write_stream(path, tokio_util::io::ReaderStream::new(file))
            .await
    }

    // ----- deleting, copying, moving -----

    /// Deletes a file. Deleting a missing file succeeds.
    ///
    /// # Errors
    ///
    /// [`InvalidPath`], or the service's error.
    pub async fn delete(&self, path: &str) -> Result<()> {
        let path = normalize(path, false)?;
        self.driver.delete(&path).await
    }

    /// Deletes several files.
    ///
    /// # Errors
    ///
    /// The first failure, naming how many files the service refused to delete.
    pub async fn delete_many(&self, paths: impl IntoIterator<Item: AsRef<str>>) -> Result<()> {
        let paths = paths
            .into_iter()
            .map(|path| normalize(path.as_ref(), false))
            .collect::<Result<Vec<_>>>()?;
        let mut failed = self.driver.delete_many(&paths).await;
        match failed.len() {
            0 => Ok(()),
            count => {
                let (path, error) = failed.swap_remove(0);
                Err(error.context(format!(
                    "can't delete `{path}` ({count} of {} files failed)",
                    paths.len()
                )))
            }
        }
    }

    /// Copies a file within this disk, on the service's side when it can.
    ///
    /// # Errors
    ///
    /// [`NotFound`](crate::NotFound), [`InvalidPath`], or the service's error.
    pub async fn copy(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (normalize(from, false)?, normalize(to, false)?);
        if from == to {
            return Ok(());
        }
        if self.driver.copy(&from, &to).await? {
            return Ok(());
        }
        let file = self.driver.read(&from, None).await?;
        self.driver
            .write(&to, file.stream, content_type(file.metadata))
            .await
    }

    /// Moves a file within this disk, renaming on the service's side when it can.
    ///
    /// # Errors
    ///
    /// As [`copy`](Self::copy).
    pub async fn move_to(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (normalize(from, false)?, normalize(to, false)?);
        if from == to {
            return Ok(());
        }
        if self.driver.rename(&from, &to).await? {
            return Ok(());
        }
        self.copy(&from, &to).await?;
        self.driver.delete(&from).await
    }

    /// Copies a file from this disk to a Laravel Rust disk (`laravel::storage::Disk`), streaming.
    ///
    /// # Errors
    ///
    /// As [`read_stream`](Self::read_stream), or the Laravel disk's write error.
    pub async fn copy_to_disk(
        &self,
        destination: &laravel::storage::Disk,
        path: &str,
        destination_path: &str,
    ) -> Result<()> {
        let file = self.read_stream(path).await?;
        destination
            .write_stream(destination_path, file.stream)
            .await
    }

    /// Copies a file from a Laravel Rust disk to this disk, streaming.
    ///
    /// # Errors
    ///
    /// The Laravel disk's read error, or as [`put`](Self::put).
    pub async fn copy_from_disk(
        &self,
        source: &laravel::storage::Disk,
        path: &str,
        destination_path: &str,
    ) -> Result<()> {
        let file = source.read_stream(path).await?;
        let options = WriteOptions {
            content_type: file.metadata.content_type.clone(),
            ..WriteOptions::default()
        };
        self.write_boxed(destination_path, file.stream, options)
            .await
    }

    // ----- directories -----

    /// The files directly in `directory` (`""` for the root).
    pub fn files(&self, directory: &str) -> EntryStream {
        self.list(directory, false, false)
    }

    /// The files in `directory` and every directory below it.
    pub fn all_files(&self, directory: &str) -> EntryStream {
        self.list(directory, true, false)
    }

    /// The directories directly in `directory`.
    pub fn directories(&self, directory: &str) -> EntryStream {
        self.list(directory, false, true)
    }

    /// Every directory below `directory`.
    pub fn all_directories(&self, directory: &str) -> EntryStream {
        self.list(directory, true, true)
    }

    fn list(&self, directory: &str, recursive: bool, directories: bool) -> EntryStream {
        match normalize(directory, true) {
            Ok(directory) => self.driver.list(&directory, recursive, directories),
            Err(error) => Box::pin(stream::once(async move { Err(error) })),
        }
    }

    /// Creates a directory (a no-op on object stores).
    ///
    /// # Errors
    ///
    /// [`InvalidPath`], or the service's error.
    pub async fn make_directory(&self, path: &str) -> Result<()> {
        let path = normalize(path, false)?;
        self.driver.make_directory(&path).await
    }

    /// Whether a directory exists (on object stores: whether any file is under it).
    ///
    /// # Errors
    ///
    /// [`InvalidPath`], or the service's error.
    pub async fn directory_exists(&self, path: &str) -> Result<bool> {
        let path = normalize(path, true)?;
        self.driver.directory_exists(&path).await
    }

    /// Deletes a directory and everything in it. The root can't be deleted this way.
    ///
    /// # Errors
    ///
    /// [`InvalidPath`] for the root, or the service's error.
    pub async fn delete_directory(&self, path: &str) -> Result<()> {
        let path = normalize(path, false)?;
        self.driver.delete_directory(&path).await
    }

    // ----- URLs -----

    /// A file's public URL, from the disk's public base URL.
    ///
    /// # Errors
    ///
    /// [`Unsupported`] when the disk has no public URL.
    pub fn url(&self, path: &str) -> Result<String> {
        let path = normalize(path, false)?;
        self.driver.public_url(&path)?.ok_or_else(|| {
            Unsupported(format!(
                "the `{}` disk has no public URL: set one with `public_url`",
                self.name
            ))
            .into()
        })
    }

    /// A presigned download URL, valid for `expires_in`.
    ///
    /// # Errors
    ///
    /// [`Unsupported`] when the service can't presign.
    pub async fn temporary_url(&self, path: &str, expires_in: Duration) -> Result<String> {
        self.temporary_url_with(path, expires_in, None, None).await
    }

    /// A presigned download URL that overrides the response's `Content-Type` and
    /// `Content-Disposition`.
    ///
    /// # Errors
    ///
    /// As [`temporary_url`](Self::temporary_url).
    pub async fn temporary_url_with(
        &self,
        path: &str,
        expires_in: Duration,
        content_type: Option<&str>,
        disposition: Option<&str>,
    ) -> Result<String> {
        let signed = self
            .sign(
                path,
                expires_in,
                Signing::Download {
                    content_type,
                    disposition,
                },
            )
            .await?;
        Ok(signed.url)
    }

    /// A presigned `PUT` request for a browser to upload `path` directly.
    ///
    /// # Errors
    ///
    /// As [`temporary_url`](Self::temporary_url).
    pub async fn temporary_upload_url(
        &self,
        path: &str,
        expires_in: Duration,
        content_type: Option<&str>,
    ) -> Result<SignedRequest> {
        self.sign(path, expires_in, Signing::Upload { content_type })
            .await
    }

    async fn sign(
        &self,
        path: &str,
        expires_in: Duration,
        signing: Signing<'_>,
    ) -> Result<SignedRequest> {
        let path = normalize(path, false)?;
        self.driver
            .sign(&path, expires_in, signing)
            .await?
            .ok_or_else(|| {
                Unsupported(format!(
                    "the `{}` disk's service can't presign URLs",
                    self.name
                ))
                .into()
            })
    }
}

fn content_type(metadata: Metadata) -> WriteOptions {
    WriteOptions {
        content_type: metadata.content_type,
        ..WriteOptions::default()
    }
}

async fn collect(mut stream: ByteStream, limit: Option<u64>, path: &str) -> Result<Bytes> {
    let mut buffer = BytesMut::new();
    while let Some(chunk) = stream.next().await {
        buffer.extend_from_slice(&chunk?);
        if let Some(limit) = limit
            && buffer.len() as u64 > limit
        {
            return Err(TooLarge {
                path: path.to_owned(),
                limit,
            }
            .into());
        }
    }
    Ok(buffer.freeze())
}

/// Normalizes a storage path the way `laravel::storage` does: relative, `/`-separated, no `..`,
/// no backslashes or control characters; `.` and empty segments are dropped.
///
/// # Errors
///
/// [`InvalidPath`].
pub fn normalize(path: &str, allow_empty: bool) -> Result<String> {
    let invalid = |reason| InvalidPath {
        path: path.to_owned(),
        reason,
    };
    if path.starts_with('/') || path.contains('\\') || path.chars().any(char::is_control) {
        return Err(invalid(
            "storage paths must be relative and contain no control characters or backslashes",
        )
        .into());
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err(invalid("parent traversal is forbidden").into()),
            _ => parts.push(part),
        }
    }
    if parts.is_empty() && !allow_empty {
        return Err(invalid("a file path is required").into());
    }
    Ok(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn normalizes_like_laravel() {
        assert_eq!(normalize("a//./b/", false).unwrap(), "a/b");
        assert_eq!(normalize("", true).unwrap(), "");
        assert!(normalize("", false).is_err());
        assert!(normalize("/etc/passwd", false).is_err());
        assert!(normalize("a/../b", false).is_err());
        assert!(normalize("a\\b", false).is_err());
        assert!(normalize("a\nb", false).is_err());
    }
}
