<p align="center">
  <img src="docs/ferocast-icon.svg" alt="Ferocast icon" width="128" height="128">
</p>

# Ferocast

[![Loopthread activity](https://loopthread.dev/api/badge.svg)](https://loopthread.dev/)
[![CI](https://github.com/loopthread/ferocast/actions/workflows/ci.yml/badge.svg)](https://github.com/loopthread/ferocast/actions/workflows/ci.yml)
[![Release](https://github.com/loopthread/ferocast/actions/workflows/release.yml/badge.svg)](https://github.com/loopthread/ferocast/actions/workflows/release.yml)
[![Unstable](https://github.com/loopthread/ferocast/actions/workflows/unstable.yml/badge.svg)](https://github.com/loopthread/ferocast/actions/workflows/unstable.yml)

Ferocast is a self-hosted media library and BitTorrent streamer. Add torrents, organize movies and shows, and stream them in your browser from a single web interface.

## Features

- Web UI for torrents, a personal media library, playback, and administration
- Add torrents from magnet links, info hashes, `.torrent` uploads, or `.torrent` URLs
- Optional Torznab indexer search
- TMDB metadata, posters, and discovery rows (trending, popular, upcoming, and more)
- Browser streaming with seeking, HTTP range support, subtitles, and M3U playlists
- Playback speed, Picture-in-Picture, fullscreen, keyboard controls, and remembered volume
- Per-user progress, watched state, resume tracking, and a "Continue watching" row
- Per-user libraries, torrent ownership, admin roles, and password resets
- Disk or memory torrent cache, configurable size limit and read-ahead buffer
- HTTP with an optional HTTPS listener, proxy support, database backup/restore, and self-update from GitHub releases

There is no transcoding. Playback uses the browser's native video support, so unsupported codecs may not play.

## Quick start with Docker

Build the image from this repository:

```bash
docker build -t ferocast .
```

Released versions are also published as multi-arch images, so you can pull one instead:

```bash
docker pull ghcr.io/loopthread/ferocast:latest
```

Run it with a persistent data volume:

```bash
docker run -d \
  --name ferocast \
  --restart unless-stopped \
  -p 8090:8090 \
  -v ferocast-data:/data \
  ferocast
```

Open <http://localhost:8090>. On first launch Ferocast creates an `admin` account and prints a random password to the container logs:

```bash
docker logs ferocast
```

The container runs as UID 10001 and keeps its data in `/data`. If you bind-mount a host directory instead of using a named volume, make sure UID 10001 can write to it. If you enable HTTPS, also publish port `8091` (or whichever HTTPS port you configure).

## Run from source

Requirements:

- Rust with support for the 2024 edition
- Node.js `^22.22.2`, `^24.15.0`, or `>=26.0.0` (CI and the Docker build use Node 26)
- pnpm (the pinned version is declared in `web/package.json`; Node 26 no longer bundles Corepack, so install it with `npm install -g pnpm@9.15.9` if needed)

Build the frontend first. The Rust binary embeds `web/dist`, so this step is required before `cargo build`:

```bash
cd web
pnpm install --frozen-lockfile
pnpm build
cd ..

cargo build --release
./target/release/ferocast --data-dir ./data
```

Then open <http://localhost:8090>. The first-run admin password is printed in the terminal.

## First run

- Sign in as `admin` with the printed password and change it under **Settings**.
- Create additional accounts from the **Admin Console**, or enable self-signup there.
- Each user gets their own media library and torrent ownership rules.
- The data directory contains `ferocast.db`, the torrent cache under `cache/`, and generated TLS files under `tls/` when HTTPS is enabled. A `ferocast.lock` file prevents two processes from opening the same directory at once.

## Everyday use

1. **Add a torrent** from the Torrents page using a magnet link, bare info hash, uploaded `.torrent` file, or `.torrent` URL.
2. **Organize it** by creating a media item or importing one from TMDB, then linking the torrent to it.
3. **Play it** from the media item or torrent detail page. External subtitle files next to the video are detected automatically.
4. **Track it** with per-user progress, watched/unwatched controls, and the dashboard's Continue Watching row.
5. **Clean up** from the media grid or details page; removing an item also removes torrents that only it used and that you own.

Regular users may add magnet links, bare hashes, and `.torrent` URLs hosted by a configured Torznab indexer. Administrators can add any HTTP(S) torrent URL.

## Settings

Open **Settings** for personal options. Administrators also get the **Admin Console** for server-wide configuration:

| Area | What it controls |
| --- | --- |
| Cache | Store torrent data on disk or in memory, cache size limit, and streaming read-ahead |
| Accounts | Allow self-signup, create/remove users, change roles, and reset passwords |
| Torznab | Indexer host URL, API key, and display name for torrent search |
| TMDB | API key, API/image base URLs, and metadata cache lifetime |
| Proxy | Proxy URL and mode: peers-only or all outbound requests |
| HTTPS | HTTPS listener, certificate/key paths, HTTP redirect, and keep-media-on-HTTP |
| Updates | Check for a newer release |

The TMDB API key can also be supplied with the `TMDB_API_KEY` environment variable when the saved key is empty. Network settings (proxy and HTTPS) take effect after a restart.

## Command-line options

```text
ferocast [OPTIONS]

--host <HOST>             Listen address (default: 0.0.0.0)
--port <PORT>             HTTP port (default: 8090)
--data-dir <DIR>          Database, cache, and TLS directory (default: OS data dir/ferocast)
--trusted-proxy <IP>      Trust X-Forwarded-For from this proxy; repeatable
--open                    Open the web UI in the default browser after startup
--update-check            Check for an update and exit
--update                  Apply an available update and exit
--update-channel <CHANNEL> Release channel: stable or unstable (default: this build's channel)
--update-url <URL>        Override the GitHub releases API endpoint
```

For a reverse proxy deployment, pass `--trusted-proxy` so rate limiting sees the real client address. `--update-url` sets the endpoint for both the CLI and the Admin Console update check.

## HTTPS

Enable HTTPS in the Admin Console. If certificate and key paths are left blank, Ferocast generates a self-signed certificate under the data directory; browsers will warn until you replace it with a trusted certificate. The HTTPS port defaults to `8091`. You can also redirect HTTP to HTTPS while keeping stream and playlist paths on HTTP for clients that need them.

## Backup and updates

- **Backup** in the Admin Console downloads the SQLite database. The torrent cache is not included. Back up before upgrading.
- **Restore** uploads and validates a database, then stages it for the next restart.
- Updates are read from the project's GitHub releases, which include Linux, macOS, and Windows binaries. Standalone installs can run `ferocast --update-check` at any time; stop the server before running `ferocast --update`, which backs up the database to `ferocast.db.pre-update`, smoke-tests the downloaded binary, and replaces it after keeping a `.bak` copy (atomically on Unix; via a helper on Windows).
- Stable builds follow stable releases. Unstable builds (published on every push to `main`) follow unstable pre-releases, and the channel is detected from the running binary. Pass `--update-channel stable` or `--update-channel unstable` to `--update`/`--update-check` to switch channels explicitly; switching installs the target channel's latest build even if it is a version downgrade.
- Docker users should pull or rebuild the image rather than self-updating inside the container.

## Upgrading to 0.2

Back up the database before upgrading. The 0.2 schema migration runs
automatically on startup and moves playback progress to per-user rows. Existing
progress is assigned to the torrent owner, or to the oldest administrator when
the torrent has no owner. No manual migration is required.

The HTTP API stays on `/api/v1`; 0.2 adds fields and endpoints without breaking
existing clients. `GET /health` reports the API contract version (`1.2.0`).

## API and integrations

- Interactive API docs: <http://localhost:8090/swagger-ui>
- OpenAPI JSON: <http://localhost:8090/api-docs/openapi.json>
- Health check: `GET /health` (includes the server's `api_version`)
- Readiness: `GET /ready`
- MCP: admin-only JSON-RPC endpoint at `POST /mcp`

The HTTP API is versioned independently from the server release. The committed [`openapi.json`](openapi.json) is the contract, and `GET /health` reports the API version clients should check.

## Security notes

- Do not expose Ferocast directly to the internet without HTTPS.
- Use strong passwords and keep the admin account restricted.
- Administrators can make the server fetch arbitrary `.torrent` URLs; grant admin access carefully.
- Only download and share content you are legally allowed to.

## Development

Pull requests and pushes to `main` run the test suite and OpenAPI contract checks in GitHub Actions. See [AGENTS.md](AGENTS.md) for build order, tests, release steps, architecture, and repository-specific gotchas, [docs/ROADMAP.md](docs/ROADMAP.md) for the 0.2 plan, [docs/SMOKE_TESTS.md](docs/SMOKE_TESTS.md) for the manual release checklist, and [CHANGELOG.md](CHANGELOG.md) for release notes.
