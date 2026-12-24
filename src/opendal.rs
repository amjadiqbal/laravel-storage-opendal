//! [`OpendalDriver`]: every Apache OpenDAL service as a disk driver.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use futures_util::future::BoxFuture;
use futures_util::{StreamExt, TryStreamExt, stream};
use laravel::{Error, Result};
use opendal::{EntryMode, ErrorKind, Operator};

use crate::driver::{
    ByteRange, ByteStream, DiskDriver, EntryStream, Metadata, ReadFile, SignedRequest, Signing,
    WriteOptions,
};
use crate::error::NotFound;

/// A [`DiskDriver`] over an [`opendal::Operator`]: Azure Blob, Google Cloud Storage, S3 and its
/// look-alikes (R2, B2, MinIO, Wasabi...), SFTP, FTP, WebDAV, Dropbox, Google Drive, OneDrive,
/// the local filesystem, memory and the rest of OpenDAL's services. Enable the service with this
/// crate's `services-<name>` feature.
///
/// For the local `fs` service, set OpenDAL's `atomic_write_dir` option (a directory on the same
/// filesystem, outside the root) so a write that fails partway leaves no partial file, as
/// Laravel's local disk guarantees. Object stores are all-or-nothing already.
///
/// ```
/// use laravel_storage_opendal::{Disk, OpendalDriver};
///
/// let driver = OpendalDriver::from_uri("memory:///?root=app")?
///     .public_url("https://cdn.example.com");
/// let disk = Disk::new("media", driver);
/// assert_eq!(disk.url("a b.png")?, "https://cdn.example.com/a%20b.png");
/// # Ok::<(), laravel::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct OpendalDriver {
    operator: Operator,
    public_url: Option<String>,
}

impl OpendalDriver {
    /// A driver over an operator you built yourself, with any OpenDAL layers.
    #[must_use]
    pub fn new(operator: Operator) -> Self {
        crate::install_crypto_provider();
        Self {
            operator,
            public_url: None,
        }
    }

    /// A driver from an OpenDAL URI, such as `s3://bucket/root?region=eu-west-1` or
    /// `sftp://host:22/srv/files?user=deploy&key=/keys/id_ed25519`.
    ///
    /// # Errors
    ///
    /// When the scheme's feature isn't enabled, or the service rejects the options.
    pub fn from_uri(uri: &str) -> Result<Self> {
        crate::install_crypto_provider();
        Ok(Self::new(Operator::from_uri(uri).map_err(|error| {
            Error::from(error).context(format!(
                "can't build an OpenDAL disk from `{}`",
                redact(uri)
            ))
        })?))
    }

    /// A driver from a scheme and its options, as OpenDAL's `Operator::via_iter` takes them,
    /// such as `("gcs", [("bucket", "media"), ("credential_path", "/keys/gcs.json")])`.
    ///
    /// # Errors
    ///
    /// As [`from_uri`](Self::from_uri).
    pub fn via(
        scheme: &str,
        options: impl IntoIterator<Item = (impl Into<String>, impl Into<String>)>,
    ) -> Result<Self> {
        crate::install_crypto_provider();
        let options = options.into_iter().map(|(k, v)| (k.into(), v.into()));
        Ok(Self::new(Operator::via_iter(scheme, options).map_err(
            |error| Error::from(error).context(format!("can't build an OpenDAL `{scheme}` disk")),
        )?))
    }

    /// An empty in-memory driver.
    ///
    /// # Errors
    ///
    /// Never in practice.
    #[cfg(feature = "services-memory")]
    pub fn memory() -> Result<Self> {
        Ok(Self::new(Operator::new(
            opendal::services::Memory::default(),
        )?))
    }

    /// Sets the base URL that [`Disk::url`](crate::Disk::url) builds public URLs from, such as a
    /// CDN or a public bucket's domain.
    #[must_use]
    pub fn public_url(mut self, base: impl Into<String>) -> Self {
        self.public_url = Some(base.into().trim_end_matches('/').to_owned());
        self
    }

    /// The operator, for anything this crate doesn't wrap.
    #[must_use]
    pub fn operator(&self) -> &Operator {
        &self.operator
    }

    fn capability(&self) -> opendal::Capability {
        self.operator.info().capability()
    }
}

/// Maps OpenDAL's `NotFound` to this crate's [`NotFound`].
fn map(path: &str) -> impl FnOnce(opendal::Error) -> Error + '_ {
    move |error| {
        if error.kind() == ErrorKind::NotFound {
            NotFound::new(path).into()
        } else {
            Error::from(error)
        }
    }
}

fn metadata(meta: &opendal::Metadata) -> Metadata {
    Metadata {
        size: meta.content_length(),
        content_type: meta.content_type().map(str::to_owned),
        last_modified: meta.last_modified().map(SystemTime::from),
        etag: meta.etag().map(str::to_owned),
    }
}

fn directory_key(path: &str) -> String {
    if path.is_empty() {
        String::new()
    } else {
        format!("{path}/")
    }
}

impl DiskDriver for OpendalDriver {
    fn read<'a>(
        &'a self,
        path: &'a str,
        range: Option<ByteRange>,
    ) -> BoxFuture<'a, Result<ReadFile>> {
        Box::pin(async move {
            let stat = self.operator.stat(path).await.map_err(map(path))?;
            if stat.is_dir() {
                return Err(NotFound::new(path).into());
            }
            let meta = metadata(&stat);
            let size = meta.size;
            let (start, end) = match range {
                Some(ByteRange { start, length }) => {
                    let start = start.min(size);
                    (start, start.saturating_add(length).min(size))
                }
                None => (0, size),
            };
            if start == end {
                return Ok(ReadFile::new(meta, Box::pin(stream::empty())));
            }
            let mut reader = self.operator.reader_with(path);
            if let Some(etag) = meta.etag.as_deref()
                && self.capability().read_with_if_match()
            {
                reader = reader.if_match(etag);
            }
            let bytes = reader
                .await
                .map_err(map(path))?
                .into_bytes_stream(start..end)
                .await
                .map_err(map(path))?;
            let stream: ByteStream = Box::pin(bytes.map_err(Error::from));
            Ok(ReadFile::new(meta, stream))
        })
    }

    fn write<'a>(
        &'a self,
        path: &'a str,
        mut contents: ByteStream,
        options: WriteOptions,
    ) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let capability = self.capability();
            let mut writer = self.operator.writer_with(path);
            // Services that can't store a MIME type ignore it.
            if let Some(content_type) = options.content_type.as_deref() {
                writer = writer.content_type(content_type);
            }
            if options.if_not_exists {
                if !capability.write_with_if_not_exists() {
                    return Err(crate::Unsupported(format!(
                        "the `{}` service can't refuse to overwrite a file",
                        self.operator.info().scheme()
                    ))
                    .into());
                }
                writer = writer.if_not_exists(true);
            }
            let mut writer = writer.await.map_err(map(path))?;
            while let Some(chunk) = contents.next().await {
                let written = match chunk {
                    Ok(bytes) => writer.write(bytes).await.map_err(Error::from),
                    Err(error) => Err(error),
                };
                if let Err(error) = written {
                    let _ = writer.abort().await;
                    return Err(error);
                }
            }
            writer.close().await.map_err(map(path))?;
            Ok(())
        })
    }

    fn metadata<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<Metadata>> {
        Box::pin(async move {
            let stat = self.operator.stat(path).await.map_err(map(path))?;
            if stat.is_dir() {
                return Err(NotFound::new(path).into());
            }
            Ok(metadata(&stat))
        })
    }

    fn delete<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            match self.operator.delete(path).await {
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            }
        })
    }

    fn list(&self, directory: &str, recursive: bool, directories: bool) -> EntryStream {
        let operator = self.operator.clone();
        let prefix = directory_key(directory);
        Box::pin(
            stream::once(async move {
                let lister = operator
                    .lister_with(&prefix)
                    .recursive(recursive)
                    .await
                    .map_err(Error::from)?;
                let entries: Vec<_> = lister.try_collect().await.map_err(Error::from)?;
                let mut out = BTreeSet::new();
                for entry in entries {
                    let path = entry.path().trim_start_matches('/');
                    if path == prefix || !path.starts_with(&prefix) {
                        continue;
                    }
                    let is_dir = entry.metadata().mode() == EntryMode::DIR || path.ends_with('/');
                    let path = path.trim_end_matches('/');
                    if directories {
                        if is_dir {
                            out.insert(path.to_owned());
                        }
                        if recursive {
                            // Object stores list only files: their parents are directories too.
                            let mut parent = path;
                            while let Some((up, _)) = parent.rsplit_once('/') {
                                if up.len() < prefix.len() {
                                    break;
                                }
                                out.insert(up.to_owned());
                                parent = up;
                            }
                        }
                    } else if !is_dir {
                        out.insert(path.to_owned());
                    }
                }
                out.remove(prefix.trim_end_matches('/'));
                Ok::<_, Error>(stream::iter(out.into_iter().map(Ok)))
            })
            .map(|result| match result {
                Ok(entries) => entries.left_stream(),
                Err(error) => stream::once(async move { Err(error) }).right_stream(),
            })
            .flatten(),
        )
    }

    fn delete_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let key = directory_key(path);
            self.operator
                .delete_with(&key)
                .recursive(true)
                .await
                .or_else(|error| match error.kind() {
                    ErrorKind::NotFound => Ok(()),
                    _ => Err(error),
                })?;
            Ok(())
        })
    }

    fn make_directory<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            if self.capability().create_dir() {
                self.operator.create_dir(&directory_key(path)).await?;
            }
            Ok(())
        })
    }

    fn copy<'a>(&'a self, from: &'a str, to: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            if !self.capability().copy() {
                return Ok(false);
            }
            self.operator.copy(from, to).await.map_err(map(from))?;
            Ok(true)
        })
    }

    fn rename<'a>(&'a self, from: &'a str, to: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async move {
            if !self.capability().rename() {
                return Ok(false);
            }
            self.operator.rename(from, to).await.map_err(map(from))?;
            Ok(true)
        })
    }

    fn public_url(&self, path: &str) -> Result<Option<String>> {
        Ok(self
            .public_url
            .as_ref()
            .map(|base| format!("{base}/{}", encode_path(path))))
    }

    fn sign<'a>(
        &'a self,
        path: &'a str,
        expires_in: Duration,
        signing: Signing<'a>,
    ) -> BoxFuture<'a, Result<Option<SignedRequest>>> {
        Box::pin(async move {
            let capability = self.capability();
            let request = match signing {
                Signing::Download {
                    content_type,
                    disposition,
                } => {
                    if !capability.presign_read() {
                        return Ok(None);
                    }
                    let mut request = self.operator.presign_read_with(path, expires_in);
                    if let Some(value) = content_type {
                        request = request.override_content_type(value);
                    }
                    if let Some(value) = disposition {
                        request = request.override_content_disposition(value);
                    }
                    request.await?
                }
                Signing::Upload { content_type } => {
                    if !capability.presign_write() {
                        return Ok(None);
                    }
                    let mut request = self.operator.presign_write_with(path, expires_in);
                    if let Some(value) = content_type {
                        request = request.content_type(value);
                    }
                    request.await?
                }
            };
            Ok(Some(SignedRequest::new(
                request.method().clone(),
                request.uri().to_string(),
                request.header().clone(),
            )))
        })
    }
}

fn encode_path(path: &str) -> String {
    const SEGMENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    path.split('/')
        .map(|segment| percent_encoding::utf8_percent_encode(segment, SEGMENT).to_string())
        .collect::<Vec<_>>()
        .join("/")
}

/// Hides a URI's query and user info, which may hold secrets, in error messages.
fn redact(uri: &str) -> String {
    let without_query = uri.split('?').next().unwrap_or(uri);
    match without_query.split_once("://") {
        Some((scheme, rest)) => match rest.split_once('@') {
            Some((_, host)) => format!("{scheme}://***@{host}"),
            None => without_query.to_owned(),
        },
        None => without_query.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::{encode_path, redact};

    #[test]
    fn redacts_secrets() {
        assert_eq!(
            redact("s3://bucket/x?secret_access_key=abc"),
            "s3://bucket/x"
        );
        assert_eq!(redact("sftp://me:pw@host/srv"), "sftp://***@host/srv");
    }

    #[test]
    fn encodes_segments() {
        assert_eq!(encode_path("a b/ü.png"), "a%20b/%C3%BC.png");
    }
}
