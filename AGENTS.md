# AGENTS.md

Ferocast is a self-hosted media library and BitTorrent streamer: an Axum 0.8 Rust backend with a Vue 3 SPA that is embedded into the binary at compile time.

## Build and verify

- `web/dist` is gitignored. If it is missing, every Rust build/check/test fails in `src/web.rs` because `RustEmbed` cannot find the folder. Build it first:
  ```
  cd web && pnpm install --frozen-lockfile && pnpm build
  ```
- Rebuild the frontend after UI/asset changes; `cargo` embeds the current `web/dist`, so the binary otherwise serves stale files.
- Rust checks: `cargo fmt --check`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked`. CI also runs `cargo test --locked` on macOS and Windows.
- Focused Rust test: `cargo test <name>`; HTTP integration tests only: `cargo test --test api <name>`.
- On Linux, Rust builds/tests also need the OpenSSL development package (`libssl-dev` and `pkg-config` on Debian/Ubuntu, as CI installs); without it, linking fails with undefined `EVP_*` symbols even though compilation succeeds.
- Frontend tests: `cd web && pnpm test` (Vitest + happy-dom). Single file: `pnpm test src/views/Settings.test.ts`. `pnpm build` also type-checks with `vue-tsc`.
- Toolchain pins live in the manifests: Rust in `rust-toolchain.toml` (keep it in step with the Dockerfile builder image), Node engines and the pnpm `packageManager` pin in `web/package.json` (CI and Docker use Node 26). Node 26+ no longer bundles Corepack, so install pnpm with `npm install -g pnpm@9.15.9` if it is not already available.
- CI lives in `.github/workflows/ci.yml` (pull requests and pushes to `main`) and runs these same commands on top of a `web` job that builds `web/dist` and passes it as an artifact to the Rust, OpenAPI, and cross-platform jobs (`fmt` runs standalone). Its `openapi` job regenerates the spec, fails if `openapi.json` is stale, and blocks breaking contract changes. Use `--locked` locally when you want to match CI exactly.
- Documentation-only changes — only `docs/**` or root-level `*.md` (this file included), via the shared `code-changed` gate — skip the CI and unstable jobs; the aggregate `ci` check still passes. Nested Markdown counts as code, so e.g. `icons/README.md` triggers full CI.

## Run locally

- `cargo run -- --data-dir /tmp/ferocast-dev` (defaults: `0.0.0.0:8090`; without `--data-dir`, the OS data directory plus `ferocast`).
- A `ferocast.lock` file in the data dir prevents two processes from opening it; restore stages a database that is applied on the next startup, before the storage connection opens. Restart semantics differ by setting: HTTPS listener and the torrent-peer proxy (baked into the librqbit session at construction) are read only at startup, while HTTP clients in `mode: all` read `settings.proxy` live per request (`src/http.rs`).
- First launch creates an `admin` user and prints a random password once. The database is `<data-dir>/ferocast.db`; torrent cache is `<data-dir>/cache`; generated TLS certs go in `<data-dir>/tls`.
- Frontend dev server: start the backend, then `cd web && pnpm dev`. Vite proxies `/api`, `/mcp`, `/stream`, `/play`, `/subs`, and other backend paths to `127.0.0.1:8090`; add new top-level backend prefixes to `web/vite.config.ts`.
- `TMDB_API_KEY` is used when `settings.tmdb.api_key` is empty. `RUST_LOG` controls logging.

## Architecture

- `src/main.rs` bootstraps the server. `src/router.rs` owns all route registration. `src/state.rs` (`AppState`) holds the torrent service, SQLite storage, settings, the library-link lock, a settings-write lock, trusted proxies, the update URL, and the HTTP port.
- `src/handlers/*` are HTTP handlers. `src/services/torrent.rs` defines the `TorrentService` trait; `librqbit.rs` is production and `mock.rs` is for tests. Adding a required trait method means updating `MockTorrentService` too.
- `src/storage/sqlite.rs` uses one serialized SQLite connection (semaphore plus `spawn_blocking` in `Storage::run`). There is no external migration framework; the schema is versioned in code with `PRAGMA user_version`/`SCHEMA_VERSION` (currently 2, the frozen 0.1.0 baseline). `Storage::new` (`initialize`) stamps a fresh database at `SCHEMA_VERSION` from the `init_schema` DDL, checks an existing database's version before creating any schema, and refuses other versions (older = pre-0.1.0 unstable, start with a fresh data directory; newer = downgrade). To change the schema after 0.1.0: update the fresh `CREATE`, add one ordered step per version in `migrate_schema`, bump `SCHEMA_VERSION`, and add an upgrade test starting from the frozen previous-version fixture in the storage tests (`baseline_v2_database`); never edit that fixture.
- `src/openapi.rs` is the utoipa spec (Swagger at `/swagger-ui`, JSON at `/api-docs/openapi.json`).
- SPA code is in `web/src` (Vue 3, Vue Router, Tailwind 4). `@/` aliases `web/src`; `web/src/api.ts` is the shared same-origin fetch wrapper.
- `icons/` is the single source of truth for the mark; `icons/README.md` has the export commands and design tokens. Edit the SVGs there and regenerate the rasters in `web/public` from them — do not hand-edit exports or add another copy of the mark. The mapping is not uniform: `icon-full.svg` feeds PWA `purpose: any` and native icons, `icon-maskable.svg` maskable, `favicon.svg` the favicons, `banner*.svg` the TV banner, and `icon.svg` is the rounded-square web master.

## Route and API gotchas

- Use Axum 0.8 path syntax: `/{hash}` and `/{*path}`. The older `:hash` syntax will not match.
- Unmatched paths fall back to `index.html` (HTTP 200), so a mistyped API URL can look like a successful HTML response instead of a 404.
- Adding a route requires updating all of: `src/router.rs`, the handler's `#[utoipa::path]`, the `paths(...)` list in `src/openapi.rs` (plus `components(schemas(...))` there for any new DTOs), and `ROUTED_PATHS` in that file's test (it asserts every route is documented).
- `src/openapi.rs::API_VERSION` is the API contract version, independent of the crate version; it is used for `openapi.json`'s `info.version` and `/health`'s `api_version`. After changing the API run `cargo run --bin dump-openapi > openapi.json` (CI uses `--locked --quiet`) and commit the result; CI fails if the spec is stale, and breaking PRs fail unless `API_VERSION` gets a major bump (with a new `/api/vN` prefix and deprecation window) or they carry the `api-breaking` label.
- Protected routes accept a Bearer session token, `?token=`, the `ferocast_session` cookie, or HTTP Basic (rate-limited). Minted stream tokens are narrower than `?token=` sessions: each is valid only for the exact `/stream/{hash}/{id}` it was issued for. Admin access is enforced by path prefix in `src/auth.rs::ADMIN_PATHS` (`starts_with`); new admin endpoints must be added there or checked explicitly in the handler (as `/mcp` does). `X-Forwarded-For` is honoured only when the peer is in `--trusted-proxy`.
- Handler API errors are JSON `{"error": "..."}`. `ServiceError::Internal` logs details and returns only `internal error`. The auth middleware is the exception: its 401/403 rejections are plain text, not JSON.
- `/mcp` is an admin-only JSON-RPC-over-POST endpoint, not an SSE or streamable MCP server.

## Tests

- `tests/api.rs` drives the real router with `MockTorrentService` and a fresh temporary SQLite database per test; auth defaults to `Bearer test-admin-token`. Add end-to-end HTTP behavior there.
- Unit tests are `#[cfg(test)] mod tests` in source files. The suite needs no network or external services.

## Releases and repo workflow

- `main` is protected: work on a branch and merge via pull request (required aggregate `ci` check; the branch must be up to date). Merge via squash PRs, so the PR title becomes the commit subject — titles must follow Conventional Commits (enforced by `.github/workflows/pr-title.yml`, which delegates to the shared `loopthread/workflows` workflow).
- Versioning and `CHANGELOG.md` are owned by `release-please` (shared `loopthread/workflows` workflow, configured in `release-please-config.json`): it bumps `Cargo.toml`, `Cargo.lock`, `web/package.json`, and `.release-please-manifest.json` together. Merging its release PR only lands the version bump — release-please itself does not tag or publish; a stable release publishes only when a maintainer pushes the `vX.Y.Z` tag manually. Never bump versions, touch the manifest, or edit `CHANGELOG.md` by hand. Do not merge the release PR before its CI is green.
- The in-app updater reads the GitHub releases API (`src/updater.rs`; default endpoint `DEFAULT_UPDATE_URL` in `src/config.rs`, overridable with `--update-url` which also feeds the Admin Console check). For the candidate stable/moving-unstable release it fetches `manifest.json` (written by the shared publish workflow) for the version and each asset's SHA-256/size, falling back to tag/title plus the GitHub asset digest for older releases. It expects assets named `ferocast-<version>-<target>.<ext>` — `.tar.gz` everywhere except Windows `.zip`. Supported targets are Linux x86_64/aarch64, macOS x86_64/aarch64, and Windows x86_64.
- Stable path (armed, but not used yet): `.github/workflows/release.yml` triggers on `v*` tags excluding `v*-unstable.*`, and its `verify-version` job fails if the tag, `Cargo.toml`, and `Cargo.lock` disagree. It then gates on the web build and Rust tests, builds the five targets above (aarch64 Linux on a native arm runner), publishes via the shared publish workflow with generated notes and a `manifest.json`, and its Docker job would push a multi-arch `ghcr.io/loopthread/ferocast` image tagged with both the version and `latest`. No stable release — and therefore no `latest` image — exists yet; only the moving `unstable` prerelease below does (check `gh release list` rather than assuming). Before pushing a stable tag, smoke-test the release build manually, including the Docker image and an upgrade from a pre-release database.
- Unstable builds are published on every push to `main` that changes code (documentation-only pushes skip them; manual dispatch always runs) by `.github/workflows/unstable.yml`, as one moving `unstable` prerelease that the shared publish workflow replaces on each build, titled `v<base>-unstable.<YYYYMMDD>.<short-sha>` with the Cargo version as the base. The workflow embeds that version through `FEROCAST_BUILD_VERSION` (see `build.rs` and `src/config.rs::VERSION`). The updater auto-detects the channel from the running binary's version; `--update-channel` overrides it. Unstable builds publish binaries only — no Docker image is published for the unstable channel (per `release-contract` §2 in `loopthread/agents`: no per-push multi-arch builds and no accumulating stamped tags); build the image locally from the `Dockerfile` if needed.
- Docker image runs as UID/GID 10001 with data in `/data` and defaults to `--host 0.0.0.0 --port 8090 --data-dir /data`; the `Dockerfile` only `EXPOSE`s 8090, so if HTTPS is enabled (default settings port 8091) publish that port too.
