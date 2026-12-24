//! # laravel-storage-opendal
//!
//! Custom storage disks for [Laravel Rust](https://github.com/laravel/rust-framework), today:
//!
//! - **a filesystem driver interface**, [`DiskDriver`]: six required methods (read with an
//!   optional range, streamed write, metadata, delete, list, delete a directory) and working
//!   defaults for the rest (exists, batch delete, directories, native copy/rename, public and
//!   presigned URLs);
//! - **an adapter for every [Apache OpenDAL](https://opendal.apache.org) service**,
//!   [`OpendalDriver`]: Azure Blob, Google Cloud Storage, Cloudflare R2, Backblaze B2, S3 and
//!   MinIO, SFTP, FTP, WebDAV, Dropbox, Google Drive, OneDrive, Alibaba OSS, Tencent COS, Huawei
//!   OBS, OpenStack Swift, HTTP, the local filesystem and memory, each behind a
//!   `services-<name>` feature;
//! - [`Disk`], with the method names of `laravel::storage::Disk` (`put`, `get`, `read_stream`,
//!   `write_stream`, `exists`, `files`, `all_files`, `copy`, `move_to`, `url`,
//!   `temporary_url`, `temporary_upload_url`...), plus `copy_to_disk` / `copy_from_disk` to
//!   stream files to and from any built-in Laravel disk;
//! - a service provider that builds disks from `.env`, and [`fake`] for tests.
//!
//! Laravel Rust 0.5's `laravel::storage` only knows local, S3, Laravel Cloud and read-through
//! disks: `DiskConfig` and the store behind `Disk` are closed enums, so a crate can't add a
//! driver to `storage::disk("name")`. This crate therefore keeps its own registry,
//! [`disk`]`("name")`. The trait is shaped like core's internal store dispatch, so if core
//! opens a `DiskConfig::Custom` hook (proposed upstream), every [`DiskDriver`] can be plugged in
//! there with a thin adapter and application code keeps the same method calls.
//!
//! ## Quick start
//!
//! ```toml
//! [dependencies]
//! laravel-storage-opendal = { version = "0.1", features = ["services-gcs", "services-sftp"] }
//! ```
//!
//! ```dotenv
//! OPENDAL_DISKS=media,backups
//! OPENDAL_MEDIA_URI=gcs://acme-media/app?credential_path=/secrets/gcs.json
//! OPENDAL_MEDIA_PUBLIC_URL=https://storage.googleapis.com/acme-media/app
//! OPENDAL_BACKUPS_URI=sftp://backup.example.com:22/srv/backups?user=deploy&key=/secrets/id_ed25519
//! ```
//!
//! ```no_run
//! use laravel::Application;
//! use laravel_storage_opendal::OpendalStorageServiceProvider;
//!
//! let app = Application::configure().with_providers(|providers| {
//!     providers.add(OpendalStorageServiceProvider::new());
//! });
//! # let _ = app;
//! ```
//!
//! ```no_run
//! # async fn handler() -> laravel::Result<()> {
//! let media = laravel_storage_opendal::disk("media").await?;
//! media.put("avatars/1.png", vec![0x89, b'P', b'N', b'G']).await?;
//! let url = media.url("avatars/1.png")?;
//! let signed = media
//!     .temporary_url("avatars/1.png", std::time::Duration::from_secs(300))
//!     .await?;
//! # let _ = (url, signed); Ok(()) }
//! ```
//!
//! ## Your own driver
//!
//! Implement [`DiskDriver`] for any client and register it with
//! [`OpendalStorageServiceProvider::driver`]; it gets the whole [`Disk`] API.
#![cfg_attr(docsrs, feature(doc_cfg))]

mod disk;
pub mod driver;
mod error;
mod opendal;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::foundation::ServiceProvider;

pub use crate::disk::{Disk, normalize};
pub use crate::driver::{
    ByteRange, ByteStream, DiskDriver, EntryStream, Metadata, ReadFile, SignedRequest, Signing,
    WriteOptions,
};
pub use crate::error::{InvalidPath, NotFound, TooLarge, Unsupported};
pub use crate::opendal::OpendalDriver;
/// The OpenDAL version this crate builds on, re-exported so applications can build operators
/// and layers without pinning a matching version.
pub use ::opendal as opendal_core;

/// Installs rustls' aws-lc provider once, so OpenDAL's HTTP services can open TLS connections.
/// Another provider installed first wins.
pub(crate) fn install_crypto_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

/// The application's custom disks, by name.
#[derive(Debug, Default)]
pub struct Disks {
    disks: RwLock<HashMap<String, Disk>>,
    problems: HashMap<String, String>,
}

impl Disks {
    /// The disk named `name`.
    ///
    /// # Errors
    ///
    /// When no disk has that name; the message carries the configuration problem when the
    /// disk failed to build.
    pub fn disk(&self, name: &str) -> laravel::Result<Disk> {
        if let Some(disk) = self
            .disks
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
        {
            return Ok(disk.clone());
        }
        Err(laravel::Error::msg(match self.problems.get(name) {
            Some(problem) => {
                format!("laravel-storage-opendal: the `{name}` disk isn't configured: {problem}")
            }
            None => format!("laravel-storage-opendal: no custom disk is named `{name}`"),
        }))
    }

    /// The names of the configured disks, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .disks
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect();
        names.sort();
        names
    }

    /// Adds or replaces a disk.
    pub fn insert(&self, disk: Disk) {
        self.disks
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(disk.name().to_owned(), disk);
    }

    /// Replaces `name` with an empty in-memory disk and returns it.
    ///
    /// # Errors
    ///
    /// Never in practice.
    #[cfg(feature = "services-memory")]
    pub fn fake(&self, name: &str) -> laravel::Result<Disk> {
        let disk = Disk::memory(name)?;
        self.insert(disk.clone());
        Ok(disk)
    }
}

#[derive(Debug, Clone)]
enum Source {
    Driver(Arc<dyn DiskDriver>),
    Uri {
        uri: String,
        public_url: Option<String>,
    },
}

/// Registers [`Disks`]: the disks named in `OPENDAL_DISKS` and any added in code.
///
/// For each name in the comma-separated `OPENDAL_DISKS`, the provider reads
/// `OPENDAL_<NAME>_URI` (an OpenDAL URI) and optionally `OPENDAL_<NAME>_PUBLIC_URL`. A disk
/// that fails to build doesn't stop the application; [`disk`] reports the problem.
///
/// ```no_run
/// use laravel::Application;
/// use laravel_storage_opendal::{OpendalDriver, OpendalStorageServiceProvider};
///
/// let app = Application::configure().with_providers(|providers| {
///     providers.add(
///         OpendalStorageServiceProvider::new()
///             .uri("exports", "fs:///var/exports")
///             .driver("scratch", OpendalDriver::memory().unwrap()),
///     );
/// });
/// # let _ = app;
/// ```
#[derive(Debug, Clone, Default)]
pub struct OpendalStorageServiceProvider {
    disks: Vec<(String, Source)>,
    from_env: Arc<Mutex<Vec<(String, Source)>>>,
}

impl OpendalStorageServiceProvider {
    /// Only the disks from the environment.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a disk from an OpenDAL URI.
    #[must_use]
    pub fn uri(mut self, name: &str, uri: &str) -> Self {
        self.disks.push((
            name.to_owned(),
            Source::Uri {
                uri: uri.to_owned(),
                public_url: None,
            },
        ));
        self
    }

    /// Adds a disk backed by any [`DiskDriver`], such as an [`OpendalDriver`] with layers, or
    /// another crate's driver.
    #[must_use]
    pub fn driver(mut self, name: &str, driver: impl DiskDriver) -> Self {
        self.disks
            .push((name.to_owned(), Source::Driver(Arc::new(driver))));
        self
    }
}

fn env_key(name: &str, suffix: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("OPENDAL_{name}_{suffix}")
}

/// Reads the disks that `OPENDAL_DISKS` names.
fn disks_from_env(env: &Env) -> Vec<(String, Source)> {
    let Some(list) = env.get::<String>("OPENDAL_DISKS") else {
        return Vec::new();
    };
    list.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            let uri = env.get::<String>(&env_key(name, "URI")).unwrap_or_default();
            let public_url = env
                .get::<String>(&env_key(name, "PUBLIC_URL"))
                .filter(|url| !url.is_empty());
            (name.to_owned(), Source::Uri { uri, public_url })
        })
        .collect()
}

fn build(name: &str, source: &Source) -> laravel::Result<Disk> {
    match source {
        Source::Driver(driver) => Ok(Disk::from_arc(name, Arc::clone(driver))),
        Source::Uri { uri, public_url } => {
            if uri.is_empty() {
                return Err(laravel::Error::msg(format!(
                    "set {} to an OpenDAL URI",
                    env_key(name, "URI")
                )));
            }
            let mut driver = OpendalDriver::from_uri(uri)?;
            if let Some(url) = public_url {
                driver = driver.public_url(url);
            }
            Ok(Disk::new(name, driver))
        }
    }
}

impl ServiceProvider for OpendalStorageServiceProvider {
    fn config(&self, _config: &mut Config, env: &Env) {
        *self.from_env.lock().unwrap_or_else(PoisonError::into_inner) = disks_from_env(env);
    }

    fn register(&self, app: &mut Registrar) {
        let mut disks = HashMap::new();
        let mut problems = HashMap::new();
        let from_env = self
            .from_env
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for (name, source) in from_env.iter().chain(&self.disks) {
            match build(name, source) {
                Ok(disk) => {
                    problems.remove(name);
                    disks.insert(name.clone(), disk);
                }
                Err(error) => {
                    problems.insert(name.clone(), format!("{error:#}"));
                }
            }
        }
        app.singleton(move |_app: Container| {
            let disks = disks.clone();
            let problems = problems.clone();
            async move {
                Ok(Disks {
                    disks: RwLock::new(disks),
                    problems,
                })
            }
        });
    }
}

/// The custom disk named `name`, from the application.
///
/// # Errors
///
/// When [`OpendalStorageServiceProvider`] isn't registered or no disk has the name.
///
/// # Panics
///
/// Outside the application, as `laravel::resolve` does.
pub async fn disk(name: &str) -> laravel::Result<Disk> {
    laravel::resolve::<Disks>().await?.disk(name)
}

/// Replaces the custom disk named `name` with an empty in-memory one for this application and
/// returns it, as `laravel::storage::fake` does for built-in disks.
///
/// # Errors
///
/// When the provider isn't registered.
///
/// # Panics
///
/// Outside the application.
#[cfg(feature = "services-memory")]
pub async fn fake(name: &str) -> laravel::Result<Disk> {
    laravel::resolve::<Disks>().await?.fake(name)
}
