# Manual smoke tests

Run these before tagging a release. They cover the browser flows that automated
unit and HTTP tests intentionally do not drive.

## Setup

1. Build the frontend and backend:

   ```bash
   cd web && pnpm install --frozen-lockfile && pnpm build && cd ..
   cargo build
   ```

2. Start a fresh instance:

   ```bash
   cargo run -- --data-dir /tmp/ferocast-smoke
   ```

3. Note the generated `admin` password from the logs and open
   <http://localhost:8090>.

## Accounts

- [ ] Sign in as `admin`.
- [ ] Change the admin password in Settings; verify other sessions are signed
      out.
- [ ] Create a regular user in the Admin Console.
- [ ] Sign in as that user in a private window.
- [ ] As admin, promote the user to admin; verify the role badge changes.
- [ ] Demote the user back to a regular account.
- [ ] Reset the user's password; verify their active session is signed out and
      the new password works.
- [ ] Confirm the sidebar/mobile header shows the correct username and role.
- [ ] Open Settings → Active sessions and revoke another session.

## Library

- [ ] Add a torrent (magnet, uploaded `.torrent`, or indexer result).
- [ ] Link it to an existing library item or create a new TMDB item.
- [ ] Refresh the Media page; the item appears under “Date added”.
- [ ] Edit title, overview, and tags on the details page; verify the changes
      survive a reload.
- [ ] Filter the library by search, tag, and sort order.
- [ ] Remove the item from the media card; verify it disappears.
- [ ] Add it again, then remove it from the details page; verify the
      “In library” control becomes “Add to library”.
- [ ] Confirm a torrent that is still linked elsewhere is not deleted, while an
      owned unlinked torrent is removed with its cache.

## Playback

- [ ] Open a media item and play a video file.
- [ ] Seek forward/backward and pause/resume.
- [ ] Change playback speed; close and reopen the player and verify the speed is
      remembered.
- [ ] Adjust volume and mute; close and reopen and verify volume is remembered.
- [ ] Toggle Picture-in-Picture (where supported) and fullscreen.
- [ ] Use keyboard shortcuts: Space, ←/→, `F`, and `M`.
- [ ] Select a subtitle track, close, and reopen; verify the choice is
      remembered.
- [ ] Stop partway through, return to the dashboard, and verify Continue
      Watching offers the correct file.
- [ ] Resume from Continue Watching and verify the position is restored.
- [ ] Mark a file watched from Media details and from Torrent details; verify
      the labels update and the item leaves Continue Watching.
- [ ] Mark it unwatched and verify it can appear in Continue Watching again.
- [ ] Dismiss a Continue Watching card and verify it disappears.

## Administration and operations

- [ ] Check `/health` and `/ready`.
- [ ] Download a database backup and verify the file is valid.
- [ ] Stage a restore with that backup; restart and verify the data is present.
- [ ] Check for updates from the Admin Console.
- [ ] Toggle signup, save, and verify the login/signup page reflects it.
- [ ] Change the cache limit and read-ahead values; verify the settings persist.
- [ ] Run the frontend and backend test suites:
      `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
      `cargo test`, `cd web && pnpm test && pnpm build`.

## Mobile layout

- [ ] Open the UI at a narrow width.
- [ ] Open and close the navigation menu.
- [ ] Verify the current user and role are visible.
- [ ] Add/remove a library item and dismiss a Continue Watching card.
- [ ] Play a file and verify the player remains usable.

## Upgrade check

- [ ] Start 0.1.x with a small library and some playback progress.
- [ ] Back up the database, then run the 0.1.0 build against the same data
      directory.
- [ ] Verify the library, users, and torrents are intact.
- [ ] Verify old progress appears for the torrent owner or an administrator.
- [ ] Verify new progress is per-user by watching the same torrent as two
      accounts.
