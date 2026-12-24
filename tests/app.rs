//! The provider, `disk()`, `fake()` and the bridges, in a real Laravel Rust test app.
#![cfg(feature = "services-memory")]

use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;
use laravel_storage_opendal::{Disks, OpendalDriver, OpendalStorageServiceProvider};

fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_providers(|providers| {
            providers.add(
                OpendalStorageServiceProvider::new()
                    .uri("scratch", "memory:///?root=scratch")
                    .driver(
                        "cdn",
                        OpendalDriver::memory()
                            .unwrap()
                            .public_url("https://cdn.example.com"),
                    ),
            );
        })
        .with_envs([
            ("OPENDAL_DISKS", "media, broken, unset"),
            ("OPENDAL_MEDIA_URI", "memory:///?root=media"),
            ("OPENDAL_MEDIA_PUBLIC_URL", "https://media.example.com"),
            ("OPENDAL_BROKEN_URI", "nosuch://bucket?secret=hunter2"),
        ])
}

fn create() -> Application {
    configure().create()
}

#[laravel::test(app = create)]
async fn env_and_code_disks_are_registered(_app: Application) {
    let names = laravel::resolve::<Disks>().await.unwrap().names();
    assert_eq!(names, ["cdn", "media", "scratch"]);

    let media = laravel_storage_opendal::disk("media").await.unwrap();
    media.put("a.txt", "hi").await.unwrap();
    assert_eq!(media.get("a.txt").await.unwrap(), "hi");
    assert_eq!(
        media.url("a.txt").unwrap(),
        "https://media.example.com/a.txt"
    );

    let cdn = laravel_storage_opendal::disk("cdn").await.unwrap();
    assert_eq!(
        cdn.url("x/y.png").unwrap(),
        "https://cdn.example.com/x/y.png"
    );
}

#[laravel::test(app = create)]
async fn misconfigured_disks_explain_themselves(_app: Application) {
    let broken = laravel_storage_opendal::disk("broken")
        .await
        .unwrap_err()
        .to_string();
    assert!(broken.contains("isn't configured"), "{broken}");
    assert!(!broken.contains("hunter2"), "{broken}");
    let unset = laravel_storage_opendal::disk("unset")
        .await
        .unwrap_err()
        .to_string();
    assert!(unset.contains("OPENDAL_UNSET_URI"), "{unset}");
    let missing = laravel_storage_opendal::disk("nope")
        .await
        .unwrap_err()
        .to_string();
    assert!(missing.contains("no custom disk"), "{missing}");
}

#[laravel::test(app = create)]
async fn fake_replaces_a_disk(_app: Application) {
    let real = laravel_storage_opendal::disk("media").await.unwrap();
    real.put("keep.txt", "real").await.unwrap();
    let fake = laravel_storage_opendal::fake("media").await.unwrap();
    assert!(fake.missing("keep.txt").await.unwrap());
    let again = laravel_storage_opendal::disk("media").await.unwrap();
    again.put("new.txt", "x").await.unwrap();
    assert!(fake.exists("new.txt").await.unwrap());
}

#[laravel::test(app = create)]
async fn streams_to_and_from_laravel_disks(_app: Application) {
    let fake_local = laravel::storage::fake("local").unwrap();
    let local: &laravel::storage::Disk = &fake_local;
    local.put("reports/may.csv", "name,total\n").await.unwrap();

    let media = laravel_storage_opendal::disk("media").await.unwrap();
    media
        .copy_from_disk(local, "reports/may.csv", "imported/may.csv")
        .await
        .unwrap();
    assert_eq!(media.get("imported/may.csv").await.unwrap(), "name,total\n");
    assert_eq!(
        media
            .mime_type("imported/may.csv")
            .await
            .unwrap()
            .as_deref(),
        Some("text/csv")
    );

    media.put("exports/june.csv", "x,1\n").await.unwrap();
    media
        .copy_to_disk(local, "exports/june.csv", "june.csv")
        .await
        .unwrap();
    assert_eq!(local.get("june.csv").await.unwrap(), "x,1\n");
}
