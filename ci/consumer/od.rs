// Routes added to a fresh laravel/rust app by ci/consumer/setup.sh: write, read, list and sign on
// the `media` disk (RustFS through OpenDAL's S3 service in CI), and copy into the built-in local disk.
use futures_util::TryStreamExt;
use laravel::prelude::*;
use serde_json::json;

pub fn routes(route: &mut Router) {
    route.get("/od/roundtrip", roundtrip);
}

async fn roundtrip() -> laravel::Result<Json<serde_json::Value>> {
    let disk = laravel_storage_opendal::disk("media").await?;
    disk.put("consumer/hello.txt", "hello from a fresh app").await?;
    let body = disk.get("consumer/hello.txt").await?;
    let files: Vec<String> = disk.files("consumer").try_collect().await?;
    let link = disk
        .temporary_url("consumer/hello.txt", std::time::Duration::from_secs(300))
        .await?;
    disk.copy_to_disk(&laravel::storage::disk("local")?, "consumer/hello.txt", "from-media.txt")
        .await?;
    let local = laravel::storage::disk("local")?.get("from-media.txt").await?;
    Ok(Json(json!({
        "body": String::from_utf8_lossy(&body),
        "files": files,
        "link": link,
        "url": disk.url("consumer/hello.txt")?,
        "local": String::from_utf8_lossy(&local),
    })))
}
