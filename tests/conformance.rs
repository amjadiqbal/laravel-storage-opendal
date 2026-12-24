//! The same behaviour checks against the memory, local-filesystem and S3 drivers.
#![cfg(all(feature = "services-memory", feature = "services-fs"))]

use std::time::Duration;

use bytes::Bytes;
use futures_util::{TryStreamExt, stream};
use laravel_storage_opendal::{
    Disk, InvalidPath, NotFound, OpendalDriver, TooLarge, Unsupported, WriteOptions,
};

async fn names(stream: laravel_storage_opendal::EntryStream) -> Vec<String> {
    let mut names: Vec<String> = stream.try_collect().await.unwrap();
    names.sort();
    names
}

async fn conformance(disk: Disk, presigns: bool) {
    // put / get / exists / missing / metadata
    disk.put("docs/readme.txt", "hello").await.unwrap();
    assert_eq!(disk.get("docs/readme.txt").await.unwrap(), "hello");
    assert!(disk.exists("docs/readme.txt").await.unwrap());
    assert!(disk.missing("docs/nope.txt").await.unwrap());
    assert_eq!(disk.size("docs/readme.txt").await.unwrap(), 5);
    let err = disk.get("docs/nope.txt").await.unwrap_err();
    assert!(err.is::<NotFound>(), "{err:#}");
    assert!(disk.metadata("docs").await.unwrap_err().is::<NotFound>());

    // overwrite, json, ranges, limits
    disk.put("docs/readme.txt", "hello world").await.unwrap();
    disk.put("data/user.json", r#"{"name":"Taylor"}"#)
        .await
        .unwrap();
    let user: serde_json::Value = disk.json("data/user.json").await.unwrap();
    assert_eq!(user["name"], "Taylor");
    let part = disk.read_range("docs/readme.txt", 6, 5).await.unwrap();
    assert_eq!(part.metadata.size, 11);
    let bytes: Vec<Bytes> = part.stream.try_collect().await.unwrap();
    assert_eq!(bytes.concat(), b"world");
    let past_end = disk.read_range("docs/readme.txt", 50, 5).await.unwrap();
    assert!(
        past_end
            .stream
            .try_collect::<Vec<_>>()
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        disk.get_with_limit("docs/readme.txt", 3)
            .await
            .unwrap_err()
            .is::<TooLarge>()
    );
    assert_eq!(
        disk.get_with_limit("docs/readme.txt", 11)
            .await
            .unwrap()
            .len(),
        11
    );

    // streamed write of many chunks
    let chunks = (0..64).map(|i| Ok::<_, std::io::Error>(Bytes::from(vec![i as u8; 1024])));
    disk.write_stream("big/blob.bin", stream::iter(chunks))
        .await
        .unwrap();
    assert_eq!(disk.size("big/blob.bin").await.unwrap(), 64 * 1024);

    // a failing stream leaves no file
    let broken = stream::iter([
        Ok(Bytes::from_static(b"partial")),
        Err(std::io::Error::other("upload dropped")),
    ]);
    assert!(disk.write_stream("big/broken.bin", broken).await.is_err());
    assert!(disk.missing("big/broken.bin").await.unwrap());

    // copy / move
    disk.copy("docs/readme.txt", "docs/copy.txt").await.unwrap();
    disk.move_to("docs/copy.txt", "archive/2026/moved.txt")
        .await
        .unwrap();
    assert!(disk.missing("docs/copy.txt").await.unwrap());
    assert_eq!(
        disk.get("archive/2026/moved.txt").await.unwrap(),
        "hello world"
    );
    assert!(
        disk.copy("docs/nope.txt", "x.txt")
            .await
            .unwrap_err()
            .is::<NotFound>()
    );

    // listings
    assert_eq!(names(disk.files("docs")).await, ["docs/readme.txt"]);
    assert_eq!(
        names(disk.all_files("")).await,
        [
            "archive/2026/moved.txt",
            "big/blob.bin",
            "data/user.json",
            "docs/readme.txt"
        ]
    );
    assert_eq!(
        names(disk.directories("")).await,
        ["archive", "big", "data", "docs"]
    );
    assert_eq!(
        names(disk.all_directories("archive")).await,
        ["archive/2026"]
    );
    assert!(disk.directory_exists("archive/2026").await.unwrap());
    assert!(!disk.directory_exists("nothing").await.unwrap());

    // directories
    disk.make_directory("empty").await.unwrap();
    disk.delete_directory("archive").await.unwrap();
    assert!(disk.missing("archive/2026/moved.txt").await.unwrap());
    assert!(!disk.directory_exists("archive").await.unwrap());

    // deletes
    disk.delete("docs/nope.txt").await.unwrap();
    disk.delete_many(["docs/readme.txt", "data/user.json"])
        .await
        .unwrap();
    assert!(disk.missing("docs/readme.txt").await.unwrap());

    // paths
    for bad in ["/etc/passwd", "../up", "a/../b", "a\\b"] {
        assert!(
            disk.put(bad, "x").await.unwrap_err().is::<InvalidPath>(),
            "{bad}"
        );
    }
    assert!(
        disk.delete_directory("")
            .await
            .unwrap_err()
            .is::<InvalidPath>()
    );

    // URLs
    assert!(disk.url("a.txt").unwrap_err().is::<Unsupported>());
    let signed = disk
        .temporary_url("big/blob.bin", Duration::from_secs(60))
        .await;
    if !presigns {
        assert!(signed.unwrap_err().is::<Unsupported>());
        return;
    }
    let url = signed.unwrap();
    let body = reqwest::get(&url)
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(body.bytes().await.unwrap().len(), 64 * 1024);

    let upload = disk
        .temporary_upload_url(
            "uploads/direct.txt",
            Duration::from_secs(60),
            Some("text/plain"),
        )
        .await
        .unwrap();
    assert_eq!(upload.method, http::Method::PUT);
    let mut request = reqwest::Client::new().put(&upload.url).body("direct");
    for (name, value) in &upload.headers {
        request = request.header(name.as_str(), value.as_bytes());
    }
    request.send().await.unwrap().error_for_status().unwrap();
    assert_eq!(disk.get("uploads/direct.txt").await.unwrap(), "direct");
}

#[tokio::test]
async fn memory_driver() {
    conformance(Disk::memory("memory").unwrap(), false).await;
}

#[tokio::test]
async fn fs_driver() {
    let dir = tempfile::tempdir().unwrap();
    let uri = format!(
        "fs://{}",
        dir.path().display().to_string().replace('\\', "/")
    );
    let staging = tempfile::tempdir().unwrap();
    // `atomic_write_dir` makes fs writes all-or-nothing, as Laravel's local disk is.
    let driver = OpendalDriver::via(
        "fs",
        [
            ("root", dir.path().display().to_string()),
            ("atomic_write_dir", staging.path().display().to_string()),
        ],
    )
    .unwrap();
    conformance(Disk::new("local", driver), false).await;
    // the URI form builds too (a Windows drive path isn't a URI host; use `via` there)
    #[cfg(unix)]
    let disk = Disk::new("uri", OpendalDriver::from_uri(&uri).unwrap());
    #[cfg(unix)]
    {
        disk.put("x.txt", "1").await.unwrap();
        assert!(dir.path().join("x.txt").exists());
    }
    #[cfg(not(unix))]
    let _ = uri;
}

#[tokio::test]
async fn mime_type_is_guessed_and_overridable() {
    let disk = Disk::memory("m").unwrap();
    disk.put("a.png", vec![1, 2, 3]).await.unwrap();
    disk.put_with(
        "b.bin",
        "x",
        WriteOptions::default().content_type("text/plain"),
    )
    .await
    .unwrap();
    assert_eq!(
        disk.mime_type("a.png").await.unwrap().as_deref(),
        Some("image/png")
    );
    assert_eq!(
        disk.mime_type("b.bin").await.unwrap().as_deref(),
        Some("text/plain")
    );
}

#[tokio::test]
async fn public_urls_are_encoded() {
    let driver = OpendalDriver::memory()
        .unwrap()
        .public_url("https://cdn.example.com/");
    let disk = Disk::new("cdn", driver);
    assert_eq!(
        disk.url("img/a b.png").unwrap(),
        "https://cdn.example.com/img/a%20b.png"
    );
}

#[tokio::test]
async fn unknown_scheme_reports_a_redacted_error() {
    let err = OpendalDriver::from_uri("nosuch://user:secret@host/x?key=hunter2").unwrap_err();
    let message = format!("{err:#}");
    assert!(
        !message.contains("secret") && !message.contains("hunter2"),
        "{message}"
    );
}

#[tokio::test]
async fn put_file_streams_a_local_file() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("in.txt");
    std::fs::write(&source, "from disk").unwrap();
    let disk = Disk::memory("m").unwrap();
    disk.put_file("in.txt", &source).await.unwrap();
    assert_eq!(disk.get("in.txt").await.unwrap(), "from disk");
}

/// Runs against an S3 server (RustFS in CI) when `S3_ENDPOINT` is set (CI starts one; `S3_REQUIRED=1` makes a
/// missing server a failure).
#[cfg(feature = "services-s3")]
#[tokio::test]
async fn s3_driver() {
    let Ok(endpoint) = std::env::var("S3_ENDPOINT") else {
        assert!(
            std::env::var("S3_REQUIRED").is_err(),
            "S3_ENDPOINT is required"
        );
        return;
    };
    let driver = OpendalDriver::via(
        "s3",
        [
            ("bucket", "laravel"),
            ("root", "conformance"),
            ("endpoint", endpoint.as_str()),
            ("region", "us-east-1"),
            ("access_key_id", "s3admin"),
            ("secret_access_key", "s3secret-key"),
        ],
    )
    .unwrap();
    conformance(Disk::new("s3", driver), true).await;
}

/// Signing needs a crypto provider; this presigns offline, so it runs everywhere.
#[cfg(feature = "services-s3")]
#[tokio::test]
async fn s3_presigns_without_a_server() {
    let driver = OpendalDriver::via(
        "s3",
        [
            ("bucket", "laravel"),
            ("endpoint", "http://127.0.0.1:1"),
            ("region", "us-east-1"),
            ("access_key_id", "test-key"),
            ("secret_access_key", "test-secret"),
        ],
    )
    .unwrap();
    let disk = Disk::new("s3", driver);
    let url = disk
        .temporary_url_with("a b.pdf", Duration::from_secs(60), None, Some("attachment"))
        .await
        .unwrap();
    assert!(
        url.starts_with("http://127.0.0.1:1/laravel/a%20b.pdf?"),
        "{url}"
    );
    assert!(url.contains("X-Amz-Signature="), "{url}");
    let upload = disk
        .temporary_upload_url("up.txt", Duration::from_secs(60), Some("text/plain"))
        .await
        .unwrap();
    assert_eq!(upload.method, http::Method::PUT);
}
