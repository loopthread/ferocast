# AGENTS.md

Ferocast is a self-hosted media library and BitTorrent streamer: an Axum 0.8 Rust backend with a Vue 3 SPA that is embedded into the binary at compile time.

## Build and verify

- `web/dist` is gitignored. If it is missing, every Rust build/check/test fails in `src/web.rs` because `RustEmbed` cannot find the folder. Build it first:
  ```
  cd web && pnpm install --frozen-lockfile && pnpm build
  ```
- Rebuild the frontend after UI/asset changes; `cargo` embeds the current `web/dist`, so the binary otherwise serves stale files.
- Rust checks: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`.
- Focused Rust test: `cargo test <name>`; HTTP integration tests only: `cargo test --test api <name>`.
- Frontend tests: `cd web && pnpm test` (Vitest + happy-dom). Single file: `pnpm test src/views/Settings.test.ts`. `pnpm build` also type-checks with `vue-tsc`.
- Node engines are `^22.22.2 || ^24.15.0 || >=26.0.0`; pnpm is pinned via `packageManager` in `web/package.json`. Node 26+ no longer bundles Corepack, so install pnpm with `npm install -g pnpm@9.15.9` if it is not already available.
- The Rust toolchain is pinned in `rust-toolchain.toml` (currently 1.99.1, matching the Dockerfile's 1.99 series). Keep the two in step.
- CI lives in `.github/workflows/ci.yml` and runs the same commands on pull requests and pushes to `main`, except that changes limited to `docs/**` and root-level `*.md` skip it; it builds `web/dist` first and passes it to the Rust jobs. The `openapi` job regenerates the spec, fails if `openapi.json` is stale, and blocks breaking contract changes. Use `--locked` locally when you want to match CI exactly.

## Run locally

- `cargo run -- --data-dir /tmp/ferocast-dev` (defaults: `0.0.0.0:8090`; without `--data-dir`, the OS data directory plus `ferocast`).
- A `ferocast.lock` file in the data dir prevents two processes from opening it; restore stages a database that is applied on the next startup. Network settings (proxy and HTTPS) take effect after a restart.
- First launch creates an `admin` user and prints a random password once. The database is `<data-dir>/ferocast.db`; torrent cache is `<data-dir>/cache`; generated TLS certs go in `<data-dir>/tls`.
- Frontend dev server: start the backend, then `cd web && pnpm dev`. Vite proxies `/api`, `/mcp`, `/stream`, `/play`, `/subs`, and other backend paths to `127.0.0.1:8090`; add new top-level backend prefixes to `web/vite.config.ts`.
- `TMDB_API_KEY` is used when `settings.tmdb.api_key` is empty. `RUST_LOG` controls logging.

## Architecture

- `src/main.rs` bootstraps the server. `src/router.rs` owns all route registration. `src/state.rs` (`AppState`) holds the torrent service, SQLite storage, settings, the library-link lock, a settings-write lock, trusted proxies, the update URL, and the HTTP port.
- `src/handlers/*` are HTTP handlers. `src/services/torrent.rs` defines the `TorrentService` trait; `librqbit.rs` is production and `mock.rs` is for tests. Adding a required trait method means updating `MockTorrentService` too.
- `src/storage/sqlite.rs` uses one serialized SQLite connection (semaphore plus `spawn_blocking`). There is no migration framework: schema setup is `CREATE TABLE IF NOT EXISTS` plus idempotent `ALTER TABLE` statements in `Storage::new`; add new tables/columns there.
- `src/openapi.rs` is the utoipa spec (Swagger at `/swagger-ui`, JSON at `/api-docs/openapi.json`).
- SPA code is in `web/src` (Vue 3, Vue Router, Tailwind 4). `@/` aliases `web/src`; `web/src/api.ts` is the shared same-origin fetch wrapper.
- Icon sources live in `icons/` and are documented in `icons/README.md`. Export rasters into `web/public` from those SVGs; do not add another copy of the mark (purpose: any = `icon-full.svg`, maskable, favicon, TV banner).

## Route and API gotchas

- Use Axum 0.8 path syntax: `/{hash}` and `/{*path}`. The older `:hash` syntax will not match.
- Unmatched paths fall back to `index.html` (HTTP 200), so a mistyped API URL can look like a successful HTML response instead of a 404.
- Adding a route requires updating all of: `src/router.rs`, the handler's `#[utoipa::path]`, the `paths(...)` list in `src/openapi.rs`, and `ROUTED_PATHS` in that file's test (it asserts every route is documented).
- `src/openapi.rs::API_VERSION` is the API contract version, independent of the crate version; it is used for `openapi.json`'s `info.version` and `/health`'s `api_version`. After changing the API run `cargo run --bin dump-openapi > openapi.json` (CI uses `--locked --quiet`) and commit the result; CI fails if the spec is stale, and breaking PRs fail unless `API_VERSION` gets a major bump (with a new `/api/vN` prefix and deprecation window) or they carry the `api-breaking` label.
- Protected routes accept a Bearer token, `?token=`, or session cookie. Admin access is enforced by path prefix in `src/auth.rs::ADMIN_PATHS`; new admin endpoints must be added there or checked explicitly in the handler.
- API errors are JSON `{"error": "..."}`. `ServiceError::Internal` logs details and returns only `internal error`.
- `/mcp` is an admin-only JSON-RPC-over-POST endpoint, not an SSE or streamable MCP server.

## Tests

- `tests/api.rs` drives the real router with `MockTorrentService` and a fresh temporary SQLite database per test; auth defaults to `Bearer test-admin-token`. Add end-to-end HTTP behavior there.
- Unit tests are `#[cfg(test)] mod tests` in source files. The suite needs no network or external services.

## Releases

- Versioning and `CHANGELOG.md` are owned by `release-please` (shared `loopthread/workflows` workflow). Merging its release PR only lands the version bump; a stable release publishes only when a maintainer pushes the `vX.Y.Z` tag manually. Never bump versions by hand. Every commit and PR title follows Conventional Commits.
- The in-app updater reads the GitHub releases API (`src/updater.rs`; default endpoint in `src/config.rs`). It reads `manifest.json` from the candidate releases for the version, commit and asset checksum (falling back to tags/titles for older releases) and expects assets named `ferocast-<version>-<target>.<ext>`: `tar.gz` for Linux, `zip` for Windows. Supported targets are Linux x86_64/aarch64, macOS x86_64/aarch64, and Windows x86_64.
- Stable releases come from `v*` tags (`.github/workflows/release.yml`); `verify-version` fails if the tag, `Cargo.toml`, and `Cargo.lock` disagree.
- Unstable builds are published on every push to `main` that changes code (documentation-only pushes skip them) by `.github/workflows/unstable.yml` (also manual dispatch) as one moving `unstable` prerelease titled `v<version>-unstable.<YYYYMMDD>.<short-sha>`, with the Cargo version as the base. The workflow embeds that version through `FEROCAST_BUILD_VERSION` (see `build.rs` and `src/config.rs::VERSION`). The updater auto-detects the channel from the running binary's version; `--update-channel` overrides it.
- The release workflow builds Linux x86_64, Linux aarch64 (native arm runner), macOS x86_64/aarch64, and Windows x86_64 binaries, uploads them to the GitHub release with generated notes, and publishes a multi-arch `ghcr.io/loopthread/ferocast` image tagged with the version and `latest`.
- Docker image runs as UID 10001 with data in `/data`; publish port 8091 for HTTPS.
- Do not merge the release PR before CI is green. The release workflow reruns the Rust test suite before building.
