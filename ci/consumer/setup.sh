#!/usr/bin/env bash
# Install the packaged crate (exactly what `cargo package` ships) into a fresh
# laravel/rust skeleton app and add the routes and test from this folder.
# Usage: ci/consumer/setup.sh <unpacked-crate-dir> <app-dir>
set -euo pipefail
crate_dir=$(cd "$1" && pwd)
app_dir=$2
here=$(cd "$(dirname "$0")" && pwd)

git clone --depth 1 --branch 0.x https://github.com/laravel/rust "$app_dir"
cd "$app_dir"

cat >> Cargo.toml <<TOML

[dependencies.laravel-storage-opendal]
path = "$crate_dir"
features = ["services-s3"]

[dependencies.futures-util]
version = "0.3"
TOML

cp "$here/od.rs" src/routes/od.rs
cp "$here/od_test.rs" tests/opendal_storage.rs

python3 - <<'PY'
import pathlib
mod = pathlib.Path("src/routes/mod.rs")
mod.write_text(mod.read_text() + "\npub mod od;\n")
api = pathlib.Path("src/routes/api.rs")
s = api.read_text()
assert "pub fn routes(route: &mut Router) {" in s, s
s = s.replace("pub fn routes(route: &mut Router) {", "pub fn routes(route: &mut Router) {\n    crate::routes::od::routes(route);", 1)
api.write_text(s)
app = pathlib.Path("src/app.rs")
s = app.read_text()
assert "Application::configure()" in s
s = s.replace("Application::configure()", "Application::configure()\n        .with_providers(|providers| {\n            providers.add(laravel_storage_opendal::OpendalStorageServiceProvider::new());\n        })", 1)
app.write_text(s)
PY
grep -n "od\b\|opendal" src/app.rs src/routes/api.rs src/routes/mod.rs Cargo.toml
