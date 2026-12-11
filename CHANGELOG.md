# Changelog

All notable changes to Ferocast are documented here.

## Unreleased

### Added

- Unstable builds: `.github/workflows/unstable.yml` publishes a prerelease on
  every push to `main`, and the updater follows either the stable or unstable
  channel. The channel is detected from the running binary and can be
  overridden with `--update-channel`.

## [0.1.0](https://github.com/loopthread/ferocast/compare/v0.1.0...v0.1.0) (2026-12-11)


### Features

* **release:** use shared automation and manifests ([4c9090e](https://github.com/loopthread/ferocast/commit/4c9090e938566307e20aff2ba59b6b2cbb9db1cc))
* **release:** use shared automation and manifests ([75504f3](https://github.com/loopthread/ferocast/commit/75504f32466dbb7409a157391367b70cd24ba742))
* **web:** add Ferocast icon kit and PWA manifest ([50af101](https://github.com/loopthread/ferocast/commit/50af1019e178b03e3c42d3d5109e1157fa64e8e6))
* **web:** add Ferocast icon kit and PWA manifest ([a029b41](https://github.com/loopthread/ferocast/commit/a029b41fbdd3bd99daf5f3a4bdc0b217c34b30db))


### Bug Fixes

* **ci:** store Cargo.lock with LF line endings ([64d724d](https://github.com/loopthread/ferocast/commit/64d724d615f44adf75437f145552b28d7166f688))
* **ci:** store Cargo.lock with LF line endings ([71ac22b](https://github.com/loopthread/ferocast/commit/71ac22bbf06b28d3e2a309cb631c97380e55fe0a))

## 0.1.0 (2026-12-10)


### Features

* **release:** use shared automation and manifests ([4c9090e](https://github.com/loopthread/ferocast/commit/4c9090e938566307e20aff2ba59b6b2cbb9db1cc))
* **release:** use shared automation and manifests ([75504f3](https://github.com/loopthread/ferocast/commit/75504f32466dbb7409a157391367b70cd24ba742))


### Bug Fixes

* **ci:** store Cargo.lock with LF line endings ([64d724d](https://github.com/loopthread/ferocast/commit/64d724d615f44adf75437f145552b28d7166f688))
* **ci:** store Cargo.lock with LF line endings ([71ac22b](https://github.com/loopthread/ferocast/commit/71ac22bbf06b28d3e2a309cb631c97380e55fe0a))

## 0.2.0

### Added

- Remove library items from the media grid or the details page, with a
  confirmation that explains linked-torrent cleanup.
- Edit library title, overview, and tags from the details page.
- Show the signed-in account and role in the desktop sidebar and mobile header.
- Admin controls for promoting/demoting users and resetting passwords.
- Per-user playback progress, explicit watched/unwatched state, and Continue
  Watching dismissal.
- Player speed selection, Picture-in-Picture, fullscreen, keyboard shortcuts, and
  remembered volume.
- `CHANGELOG.md` and a manual smoke-test checklist.
- `created_at` on library items and `saved_at` on torrents for real date sorting.

### Changed

- Playback progress is now scoped to each user instead of being shared by
  everyone who can view a torrent.
- Continue Watching uses the player-reported duration rather than file byte
  length to decide when a file is finished.
- The HTTP API contract is now `1.2.0`; all changes are additive within
  `/api/v1`.
- Admin user listings include each account's role.

### Fixed

- Finished or near-finished files no longer stay in Continue Watching forever.
- Removing one user's progress no longer clears another user's progress for the
  same torrent.
- The default library sort now actually orders by date added.

### Upgrade notes

- Back up the database before upgrading.
- Schema version 2 is applied automatically. Existing playback progress is
  assigned to the torrent owner, or to the oldest administrator when no owner is
  recorded. No manual migration is required.
- The HTTP API remains on `/api/v1`; `GET /health` reports `1.2.0`.

## 0.1.1

- Stability and packaging release.
- Added macOS release binaries and shared the update URL with the admin UI.
- Finished moving updater messages to GitHub releases.

## 0.1.0

- Initial public release.
