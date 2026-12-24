// Run inside a fresh laravel/rust skeleton app with the packaged crate installed and an S3 server (RustFS) up.
use laravel::testing::prelude::*;

fn create() -> Application {
    app::testing::configure()
        .with_envs([
            ("OPENDAL_DISKS", "media"),
            (
                "OPENDAL_MEDIA_URI",
                "s3://laravel/consumer-app?endpoint=http%3A%2F%2F127.0.0.1%3A9000&region=us-east-1&access_key_id=s3admin&secret_access_key=s3secret-key",
            ),
            ("OPENDAL_MEDIA_PUBLIC_URL", "https://media.example.com"),
        ])
        .create()
}

#[laravel::test(app = create)]
async fn the_opendal_disk_works_in_a_fresh_app(app: Application) {
    let response = app.get("/api/od/roundtrip").await;
    response.assert_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["body"], "hello from a fresh app");
    assert_eq!(body["files"], serde_json::json!(["consumer/hello.txt"]));
    assert_eq!(body["url"], "https://media.example.com/consumer/hello.txt");
    assert_eq!(body["local"], "hello from a fresh app");
    let link = body["link"].as_str().unwrap();
    assert!(link.starts_with("http://127.0.0.1:9000/laravel/consumer-app/consumer/hello.txt?"), "{link}");
    assert!(link.contains("X-Amz-Signature="), "{link}");
}
