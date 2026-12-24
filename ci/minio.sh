#!/usr/bin/env bash
# Start MinIO on :9000 with a `laravel` bucket, for the S3 tests.
set -euo pipefail
mkdir -p /tmp/minio-data/laravel
docker run -d --name minio -p 9000:9000 -v /tmp/minio-data:/data \
  -e MINIO_ROOT_USER=minioadmin -e MINIO_ROOT_PASSWORD=minioadmin \
  minio/minio:latest server /data
for i in $(seq 1 30); do curl -fs -o /dev/null http://127.0.0.1:9000/minio/health/live && break; sleep 1; done
docker run --rm --network host --entrypoint sh minio/mc:latest -c \
  "mc alias set local http://127.0.0.1:9000 minioadmin minioadmin && mc mb --ignore-existing local/laravel"
