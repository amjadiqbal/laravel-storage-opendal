# Changelog

## 0.1.0 — 2026-12-24

- `DiskDriver`: an object-safe filesystem driver trait (ranged read, streamed write, metadata,
  delete, list, delete directory; defaults for exists, batch delete, directories, native
  copy/rename, public and presigned URLs).
- `OpendalDriver`: every Apache OpenDAL 0.60 service as a driver, from an operator, a URI or a
  scheme with options; capability-aware copy/rename/presign/conditional writes.
- `Disk`: Laravel's disk method names over any driver, plus `copy_to_disk` / `copy_from_disk`
  bridges to `laravel::storage::Disk`.
- `OpendalStorageServiceProvider`, `disk()`, `fake()`; disks from `OPENDAL_DISKS` /
  `OPENDAL_<NAME>_URI` / `OPENDAL_<NAME>_PUBLIC_URL`, with redacted configuration errors.
