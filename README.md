# laravel-storage-opendal

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/amjadiqbal/laravel-storage-opendal/main/art/banner-dark.png">
  <img alt="A switchboard of OpenDAL backends (s3, azblob, sftp, webdav...) with one cord patched from gcs into disk(&quot;media&quot;)" src="https://raw.githubusercontent.com/amjadiqbal/laravel-storage-opendal/main/art/banner-light.png">
</picture>

[![crates.io](https://img.shields.io/crates/v/laravel-storage-opendal.svg)](https://crates.io/crates/laravel-storage-opendal)
[![docs.rs](https://img.shields.io/docsrs/laravel-storage-opendal)](https://docs.rs/laravel-storage-opendal)
[![MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Custom storage disks for [Laravel Rust](https://github.com/laravel/rust-framework), working today
on Laravel Rust 0.5:

- **A filesystem driver interface.** `DiskDriver` has six required methods (ranged read,
  streamed write, metadata, delete, list, delete a directory) and working defaults for the rest
  (exists, batch delete, directories, native copy and rename, public and presigned URLs).
- **Every [Apache OpenDAL](https://opendal.apache.org) service as a disk.** `OpendalDriver`
  covers Azure Blob / Data Lake / Files, Google Cloud Storage, Cloudflare R2, Backblaze B2, S3
  and MinIO, SFTP, FTP, WebDAV, Dropbox, Google Drive, OneDrive, Alibaba OSS, Tencent COS,
  Huawei OBS, OpenStack Swift, HTTP, the local filesystem and memory. Each one sits behind a
  `services-<name>` feature, so you only compile what you use.
- **Laravel's disk API.** `Disk` has the method names of `laravel::storage::Disk`: `put`, `get`,
  `get_with_limit`, `json`, `read_stream`, `write_stream`, `put_file`, `exists`, `missing`,
  `metadata`, `size`, `last_modified`, `mime_type`, `delete`, `delete_many`, `copy`, `move_to`,
  `files`, `all_files`, `directories`, `all_directories`, `make_directory`, `directory_exists`,
  `delete_directory`, `url`, `temporary_url` and `temporary_upload_url`. It also has
  `copy_to_disk` and `copy_from_disk`, which stream files to and from any built-in Laravel disk.
- **A service provider** that builds disks from `.env`, and `fake()` for tests.

## Why a separate registry?

In Laravel Rust 0.5, `laravel::storage` only knows local, S3, Laravel Cloud and read-through
disks. `DiskConfig` and the store behind `Disk` are closed enums, so no crate can make
`storage::disk("gcs")` return a new kind of disk. People have asked for this in
[#385](https://github.com/laravel/rust-framework/issues/385) (by an OpenDAL maintainer),
[#1340](https://github.com/laravel/rust-framework/issues/1340) and the closed PRs
[#508](https://github.com/laravel/rust-framework/pull/508) and
[#740](https://github.com/laravel/rust-framework/pull/740).

So this crate keeps its own registry, `laravel_storage_opendal::disk("name")`. The method names
are the same, so moving to `storage::disk("name")` later only means changing that one call. The
trait follows core's internal store dispatch, which means a `DiskDriver` could back a future
`DiskConfig::Custom` disk through a small adapter.

## Install

```toml
[dependencies]
laravel-storage-opendal = { version = "0.1", features = ["services-gcs", "services-sftp"] }
```

The default features are `services-memory` and `services-fs`. `services-all` turns on every
portable service. `services-sftp` is separate because it needs a Unix OpenSSH setup.

## Configure

```dotenv
OPENDAL_DISKS=media,backups
OPENDAL_MEDIA_URI=gcs://acme-media/app?credential_path=/secrets/gcs.json
OPENDAL_MEDIA_PUBLIC_URL=https://storage.googleapis.com/acme-media/app
OPENDAL_BACKUPS_URI=sftp://backup.example.com:22/srv/backups?user=deploy&key=/secrets/id_ed25519
```

Each name in `OPENDAL_DISKS` reads `OPENDAL_<NAME>_URI`, which is an
[OpenDAL URI](https://docs.rs/opendal) whose options are that service's config keys, and an
optional `OPENDAL_<NAME>_PUBLIC_URL`. If a disk fails to build, the application still starts;
`disk("name")` then explains the problem, with secrets left out.

```rust
use laravel::Application;
use laravel_storage_opendal::{OpendalDriver, OpendalStorageServiceProvider};

Application::configure().with_providers(|providers| {
    providers.add(
        OpendalStorageServiceProvider::new()
            // or in code: a URI, a scheme + options, or any operator with layers
            .uri("exports", "fs:///var/exports?atomic_write_dir=/var/exports-tmp")
            .driver(
                "r2",
                OpendalDriver::via("s3", [
                    ("bucket", "assets"),
                    ("endpoint", "https://<account>.r2.cloudflarestorage.com"),
                    ("region", "auto"),
                ])
                .unwrap()
                .public_url("https://assets.example.com"),
            ),
    );
});
```

## Use

```rust
use std::time::Duration;

let media = laravel_storage_opendal::disk("media").await?;
media.put("avatars/1.png", png_bytes).await?;               // MIME type guessed: image/png
let file = media.read_stream("avatars/1.png").await?;       // metadata + byte stream
let url = media.url("avatars/1.png")?;                       // public base URL + encoded path
let link = media.temporary_url("avatars/1.png", Duration::from_secs(300)).await?;
let upload = media                                             // a browser PUTs straight to the bucket
    .temporary_upload_url("uploads/raw.mov", Duration::from_secs(600), Some("video/quicktime"))
    .await?;

// stream between this disk and Laravel's own disks
media.copy_from_disk(&laravel::storage::disk("local")?, "reports/may.csv", "reports/may.csv").await?;
```

Errors are `laravel::Result`. Check them with `error.is::<NotFound>()`, `InvalidPath`,
`TooLarge` or `Unsupported`, the same way you would with `laravel::storage`.

### Tests

```rust
let media = laravel_storage_opendal::fake("media").await?;  // empty in-memory disk, this app only
```

## Write your own driver

```rust
use laravel_storage_opendal::{DiskDriver, ByteRange, ByteStream, EntryStream, Metadata, ReadFile, WriteOptions};

#[derive(Debug)]
struct MyDrive { /* client */ }

impl DiskDriver for MyDrive {
    // read, write, metadata, delete, list, delete_directory; override copy/rename/sign when the
    // service can do them natively.
    // ...
}
```

Register it with `OpendalStorageServiceProvider::new().driver("drive", MyDrive { .. })`, and it
gets the whole `Disk` API.

**Plugging in `laravel-azure-storage`.** [`laravel-azure-storage`](https://crates.io/crates/laravel-azure-storage)
already has the same method names. Later on, an `impl DiskDriver for AzureDisk`, either in that
crate or in a small bridge crate, would let it sit in this registry next to the OpenDAL disks
while keeping its Azure-only extras (tiers, tags, user-delegation SAS).

## What each service can do

`OpendalDriver` reads OpenDAL's capability flags:

- **Copy and move.** Native when the service supports it. Otherwise the bytes are streamed and
  the source is deleted.
- **Presigned URLs.** Available on S3-style services, GCS, Azure Blob and others. Services that
  can't presign return `Unsupported`.
- **`if_not_exists` writes.** Return `Unsupported` where the service can't honour them.
- **Directories.** On object stores, directories exist only while files are in them, and
  `all_directories` builds them from file paths.
- **Local `fs` service.** Set `atomic_write_dir` so that a write that fails partway leaves no
  partial file, as Laravel's local disk guarantees.

## Status

This is 0.1, and it is tested in CI:

- the same conformance suite on memory, local fs and S3 (a RustFS server, with presigned download and
  upload);
- Linux, macOS and Windows;
- MSRV 1.99;
- a fresh `laravel/rust` app built from the packaged crate.

Other services are wired through OpenDAL, but this crate has not tested them against real
accounts.

## Credits

[Apache OpenDAL](https://opendal.apache.org) does the real work. The API mirrors Laravel's
filesystem and [Flysystem](https://flysystem.thephpleague.com). Thanks to the authors of #385,
#508 and #740 for the upstream groundwork. This crate is a community package, not affiliated
with or endorsed by Laravel or the Apache Software Foundation.

MIT licensed.
