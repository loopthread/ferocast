# Changelog

All notable changes to Ferocast are documented here.

## Unreleased

## [0.2.0](https://github.com/loopthread/ferocast/compare/v0.1.1...v0.2.0) (2026-12-23)


### Features

* **release:** use shared automation and manifests ([4c9090e](https://github.com/loopthread/ferocast/commit/4c9090e938566307e20aff2ba59b6b2cbb9db1cc))
* **release:** use shared automation and manifests ([75504f3](https://github.com/loopthread/ferocast/commit/75504f32466dbb7409a157391367b70cd24ba742))
* **web:** add Ferocast icon kit and PWA manifest ([50af101](https://github.com/loopthread/ferocast/commit/50af1019e178b03e3c42d3d5109e1157fa64e8e6))
* **web:** add Ferocast icon kit and PWA manifest ([a029b41](https://github.com/loopthread/ferocast/commit/a029b41fbdd3bd99daf5f3a4bdc0b217c34b30db))


### Bug Fixes

* address audit findings across backend and player ([#50](https://github.com/loopthread/ferocast/issues/50)) ([a72104c](https://github.com/loopthread/ferocast/commit/a72104c1fc379f9816cdc211115f0da878f1bd37))
* **ci:** store Cargo.lock with LF line endings ([64d724d](https://github.com/loopthread/ferocast/commit/64d724d615f44adf75437f145552b28d7166f688))
* **ci:** store Cargo.lock with LF line endings ([71ac22b](https://github.com/loopthread/ferocast/commit/71ac22bbf06b28d3e2a309cb631c97380e55fe0a))

## [0.1.1](https://github.com/loopthread/ferocast/compare/v0.1.0...v0.1.1) (2026-12-21)


### Bug Fixes

* address audit findings across backend and player ([#50](https://github.com/loopthread/ferocast/issues/50)) ([a72104c](https://github.com/loopthread/ferocast/commit/a72104c1fc379f9816cdc211115f0da878f1bd37))

## 0.1.0 (2026-12-14)

Initial public release: a self-hosted media library and BitTorrent streamer —
a Rust/Axum backend with the Vue 3 SPA embedded in the binary, SQLite
storage in a single data directory, and an in-app updater following the
stable and unstable channels from GitHub releases.

### Added

- Media library and torrent management: browse and search TMDB-backed items,
  add torrents by magnet link or URL, link torrents to library items, and
  remove library items from the media grid or details page, with a
  confirmation that explains linked-torrent cleanup.
- Edit library title, overview, and tags from the details page; library and
  torrent lists sort by the date items were added.
- Accounts and roles: the signed-in account and role are shown in the
  desktop sidebar and mobile header, and administrators can promote or
  demote users and reset passwords.
- Per-user playback progress with explicit watched/unwatched state and
  Continue Watching dismissal, using the player-reported duration rather
  than file byte length.
- Player speed selection, Picture-in-Picture, fullscreen, keyboard
  shortcuts, and remembered volume.
- Ferocast icon kit and PWA manifest.
- Self-updater (`--update` / `--update-check`) that reads `manifest.json`
  (sha256 and size per asset) from GitHub releases, follows the channel of
  the running binary or `--update-channel`, backs the database up to
  `ferocast.db.pre-update`, smoke-tests the downloaded binary, and keeps a
  `.bak` copy of the old binary before replacing it. The Admin Console
  update check is the same check over HTTP.
- Release binaries for Linux x86_64/aarch64, macOS x86_64/aarch64, and
  Windows x86_64, plus a stable Docker image
  (`ghcr.io/loopthread/ferocast`) tagged with the version and `latest`.
  Unstable builds publish binaries only, no Docker image.
- HTTP API contract `1.2.0`, additive within `/api/v1`; `GET /health`
  reports the API version.

### Install and upgrade notes

- 0.1.0 is the first stable release and its database schema (version 2) is
  the baseline: fresh installs create it on first startup. Back up the
  database (`ferocast.db`) before upgrading; the Admin Console backup and
  staged restore operate on that file.
- Databases from pre-0.1.0 unstable builds at an older schema are not
  opened automatically — start Ferocast with a fresh data directory. A
  database created by a newer build is refused rather than downgraded.
- Docker runs as UID/GID 10001 with data in `/data`: use a named volume, or
  make a bind-mounted host directory writable by UID 10001. Publish port
  `8091` as well if HTTPS is enabled.
