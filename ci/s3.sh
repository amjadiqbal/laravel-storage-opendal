#!/usr/bin/env bash
# Start an S3-compatible server (RustFS) on :9000 with a `laravel` bucket, for the S3 tests.
# MinIO's community images are no longer published on Docker Hub, so CI uses RustFS.
set -euo pipefail
docker run -d --name s3 -p 9000:9000 \
  -e RUSTFS_ACCESS_KEY=s3admin -e RUSTFS_SECRET_KEY=s3secret-key \
  rustfs/rustfs:1.1.0
for i in $(seq 1 60); do
  if curl -s -o /dev/null http://127.0.0.1:9000/; then break; fi
  sleep 1
done
export AWS_ACCESS_KEY_ID=s3admin AWS_SECRET_ACCESS_KEY=s3secret-key AWS_DEFAULT_REGION=us-east-1
for i in $(seq 1 30); do
  aws --endpoint-url http://127.0.0.1:9000 s3api create-bucket --bucket laravel && break
  sleep 2
done
aws --endpoint-url http://127.0.0.1:9000 s3api head-bucket --bucket laravel
