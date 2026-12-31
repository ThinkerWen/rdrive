<p align="center">
  <img src="docs/assets/logo.png" alt="RDrive" width="112">
</p>

<h1 align="center">RDrive</h1>

<p align="center">
  <strong>English</strong> · <a href="README_zh.md">简体中文</a>
</p>

<p align="center">
  A self-hosted file hub, media workspace, and sync service for individuals and families.
</p>

<p align="center">
  <a href="https://github.com/ThinkerWen/rdrive/actions/workflows/ci.yml"><img src="https://github.com/ThinkerWen/rdrive/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://github.com/ThinkerWen/rdrive/releases"><img src="https://img.shields.io/github/v/release/ThinkerWen/rdrive?display_name=tag&sort=semver" alt="Release"></a>
  <a href="https://hub.docker.com/r/thinkerwen/rdrive"><img src="https://img.shields.io/docker/pulls/thinkerwen/rdrive" alt="Docker Pulls"></a>
  <a href="https://github.com/ThinkerWen/rdrive-app"><img src="https://img.shields.io/badge/App-Android-3DDC84?logo=android&logoColor=white" alt="RDrive App"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue" alt="License"></a>
</p>

RDrive is built with Rust, Axum, SQLite, and React. The server handles files, media, sharing, storage, and incremental sync. The mobile app focuses on automatic gallery backup and media management.

> Mobile app: [ThinkerWen/rdrive-app](https://github.com/ThinkerWen/rdrive-app)

## Features

| Area | Capabilities |
| --- | --- |
| File space | Directories, chunked and resumable uploads, downloads, quotas, trash, favorites, recent files, search, version history, and ZIP downloads |
| Media center | Photos, videos, music, Live Photos, EXIF/GPS metadata, map clusters, RAW/burst groups, On This Day memories, thumbnails, and browser playback |
| Document preview | Markdown, CSV, syntax highlighting, text editing, ETag concurrency protection, and version history |
| Sharing | Short links, passwords, expiry, view and download limits, album sharing, per-share management, and automatic cleanup after expiration |
| Private vault | Unlocked with a separate password and isolated from media, search, sharing, trash, and sync data |
| Image hosting | Optional image-host module with short links, access tokens, and a PicGo-compatible upload endpoint |
| Deduplication and sync | Global content deduplication, references, device pairing, incremental changes, tombstones, and offline operations |
| Storage and backup | Local disk, a single S3-compatible backend, online migration, integrity checks, scheduled snapshots, and restore |
| Accounts and security | Argon2id, session management, HttpOnly cookies, Bearer tokens, avatars, and basic security settings |

## Run with Docker Compose

Images are published on [Docker Hub](https://hub.docker.com/r/thinkerwen/rdrive). Compose pulls the published image directly, so Rust and Node.js are not required on the host.

```bash
git clone https://github.com/ThinkerWen/rdrive.git
cd rdrive
docker compose up -d
```

Open `http://127.0.0.1:2778` and follow the setup flow to create the administrator account.

Compose starts two services by default:

- `rdrive`: web UI, API, media previews, and real-time events
- `rdrive-worker`: periodic cleanup and maintenance

The database, objects, and backups are stored under `/data` in the `rdrive-data` volume. Copy `.env.example` to `.env` to configure the port, image version, S3, backups, and security options:

```bash
cp .env.example .env
docker compose pull
docker compose up -d
```

Common maintenance commands:

```bash
docker compose ps
docker compose logs -f
docker compose pull && docker compose up -d
docker compose down
```

`docker compose down` preserves data volumes. To remove the data as well, run `docker compose down -v` explicitly.

## Desktop Downloads

Each `v*` tag publishes a Docker image and a GitHub Release. The [Releases](https://github.com/ThinkerWen/rdrive/releases) page provides these self-contained packages:

| Platform | Release asset |
| --- | --- |
| Linux x64 | `rdrive-vX.Y.Z-linux-amd64.tar.gz` |
| macOS Apple Silicon | `rdrive-vX.Y.Z-mac-arm64.tar.gz` |
| Windows x64 | `rdrive-vX.Y.Z-windows-x64.zip` |

Each package contains `rdrive`, `rdrive-worker`, `rdrive-migrate`, `rdrive-admin`, `web/dist`, an example environment file, and the license. Extract the archive and start the service from the extracted directory so `web/dist` can be found:

```bash
# Linux
./rdrive

# macOS
./rdrive

# Windows PowerShell
.\rdrive.exe
```

RDrive reads `.env` from the working directory and falls back to process environment variables. Native packages do not bundle FFmpeg, HEIC decoders, or other external tools. Missing tools do not block uploads, but the related thumbnails or video previews cannot be generated. The Docker image includes FFmpeg, `heif-convert`, `tini`, and the tools needed by its health check.

## Mobile App

[RDrive App](https://github.com/ThinkerWen/rdrive-app) is the companion Flutter client, currently Android-first. It connects to the same RDrive server and provides:

- Historical media scanning with per-directory sync selection
- Automatic backup on Wi-Fi, incremental scans, and background-keepalive guidance
- Cloud gallery, video, music, and private-vault previews
- Transfers between local and cloud content
- Manual uploads and downloads, sharing, trash, and device sync

The app and server share accounts, quotas, deduplication rules, media metadata, and sharing APIs.

## Configuration

Core settings can be changed in the web UI and persisted in SQLite. Environment variables configure the initial deployment or override runtime options.

| Variable | Default | Description |
| --- | --- | --- |
| `RDRIVE_VERSION` | `0.4.0` | Docker image version used by Compose |
| `RDRIVE_PORT` | `2778` | Host port published by Compose |
| `RDRIVE_BIND` | `127.0.0.1:2778` | Listen address; fixed to `0.0.0.0:2778` in the container |
| `RDRIVE_DATA_DIR` | `data` | Root directory for the database, objects, and derived resources |
| `RDRIVE_WEB_DIR` | `web/dist` | Frontend static assets |
| `RDRIVE_STORAGE_BACKEND` | `local` | Initial storage backend: `local` or `s3` |
| `RDRIVE_BACKUP_DIR` | `<data>/backups` | Local backup directory |
| `RDRIVE_PUBLIC_BASE_URL` | unset | Public base URL used by image-host short links and external access |
| `RDRIVE_COOKIE_SECURE` | `false` | Set to `true` for HTTPS deployments |
| `RDRIVE_MAINTENANCE_INTERVAL_SECONDS` | `3600` | Maintenance interval |

See [`.env.example`](.env.example) for the complete local setup example. S3 credentials, upload limits, image hosting, site title, sharing policies, scheduled backups, and session policies can all be configured in the admin UI.

The container runs as UID/GID `10001`. When bind-mounting a host directory, grant that user read and write access:

```bash
chown -R 10001:10001 ./data
```

## Run from Source

Requirements:

- Rust 1.89+
- Node.js 22+ and pnpm 10+
- Optional: `ffmpeg` and `ffprobe`
- Optional: `heif-convert` on Linux; `sips` is available through macOS

```bash
cp .env.example .env

cd web
pnpm install
pnpm build
cd ..

cargo run --release --bin rdrive
```

For frontend development, run the backend and Vite separately:

```bash
cargo run --bin rdrive
cd web && pnpm dev
```

Other service entry points:

```bash
cargo run --bin rdrive-worker
cargo run --bin rdrive-admin -- verify data/rdrive.db
cargo run --bin rdrive-migrate -- preflight --legacy-db old.db
```

## Storage and Backup

RDrive supports local disk and a single S3-compatible backend. Changing the backend does not move existing objects; use **Settings → Storage Operations** to copy, verify, and atomically switch them.

**Settings → Backup & Restore** supports local directories and an independent remote S3 target. Backup bundles contain a consistent SQLite snapshot, original files, avatars, and a SHA-256 manifest. Restores are written to a new directory first so the live database is never overwritten.

## Secure Deployment

- Use HTTPS behind a reverse proxy and set `RDRIVE_COOKIE_SECURE=true` and `RDRIVE_PUBLIC_BASE_URL`.
- Configure the proxy request-body limit for chunk uploads, image hosting, and media uploads.
- Forward `Range` requests and `206` responses correctly so video seeking and resumable downloads work.
- Proxy image-host links under `/i/` directly and preserve `Content-Type`, `ETag`, and cache headers.
- Apply rate limits to login, share unlocking, and upload endpoints at the proxy or gateway.
- Never expose `.env`, the SQLite database, object storage, or backup files.

## API and Project Layout

The HTTP API is served under `/api/v1`, with `GET /api/v1/health` as its health check. Browsers use HttpOnly cookies; native clients and third-party tools use `Authorization: Bearer`. See [docs/openapi.yaml](docs/openapi.yaml) for the API definition.

```text
.
├── src/                       # HTTP server and three operations binaries
├── crates/
│   ├── rdrive-domain/         # Domain entities and rules
│   ├── rdrive-application/    # Use cases, ports, and orchestration
│   ├── rdrive-infra/          # SQLite, storage, and backup adapters
│   ├── rdrive-http/           # Axum routes, auth, and streaming
│   ├── rdrive-jobs/           # Background maintenance
│   └── rdrive-migration/      # Legacy database checks and migration
├── migrations/                # SQLite schema
├── tests/                     # Integration and HTTP tests
├── web/                       # React admin interface
├── scripts/                   # Release and maintenance scripts
├── Dockerfile
└── docker-compose.yml
```

## Development and Release

Run these checks before committing:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cd web && pnpm check:i18n && pnpm build
```

CI is defined in [`.github/workflows/ci.yml`](.github/workflows/ci.yml) and covers Rust checks, tests, OpenAPI response contracts, i18n checks, and the frontend build.

The release workflow is defined in [`.github/workflows/release.yml`](.github/workflows/release.yml):

1. Triggered by a `vX.Y.Z` tag or manually.
2. Reuses the full CI workflow and builds the web assets.
3. Builds `linux-amd64`, `mac-arm64`, and `windows-x64` packages.
4. Builds and pushes the Docker Hub image; stable releases update `latest`.
5. Creates or updates the matching GitHub Release after all tagged builds succeed.

Configure the `DOCKER_USERNAME` and `DOCKER_PASSWORD` Actions Secrets in the repository. Manual runs from a branch create temporary build artifacts and branch images without creating a formal Release or replacing `latest`. Manual runs from a `v*` tag publish as a formal release.

## Contributing and License

Issues and pull requests are welcome. When adding functionality, include tests and keep the API, OpenAPI specification, and frontend behavior in sync.

This project is licensed under [AGPL-3.0](LICENSE).
