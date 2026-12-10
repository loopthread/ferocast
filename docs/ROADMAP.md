# Roadmap to 0.2

Status: pre-release (releases are cut by release-please; the first release starts at 0.1.0)

## Theme

0.2 is the **“finish the loops”** release. Ferocast already has the hard parts:
streaming with range requests, subtitles, TMDB, Torznab, per-user libraries,
sessions, TLS, backups, and self-updates. The biggest gaps are places where the
backend already supports something the UI never exposes, or where playback
state is not modelled well enough to be trusted.

Release headline: **library cleanup, per-user progress, and playback polish.**

## Guiding principles

- Prefer completing existing workflows over adding new surface area.
- Keep `/api/v1` additive; bump `API_VERSION` for additive contract changes and
  reserve `/api/v2` for a future breaking release.
- Every database change needs an upgrade path from 0.1.x and a test.
- User-visible behavior ships with a test, or a documented manual check.

## Workstreams

### 1. Library lifecycle — P0

- [x] Remove a library item from the media card and the details page, using the
      existing `DELETE /api/v1/media/{id}` endpoint. Confirm the effect on linked
      torrents and cached data.
- [x] Edit library metadata (title, overview, tags) from the details page using
      the existing `PUT /api/v1/media/{id}` endpoint.
- [x] Expose `created_at` on media items and make the default “Date added” sort
      actually order by it.
- [x] Expose torrent `saved_at` so the dashboard can show newest torrents first.
- [ ] Add consistent empty, loading, and error states for library actions.
- [ ] P1: bulk selection and removal.

**Exit criteria:** a user can add, edit, sort, and remove a title entirely from
the browser; API tests cover deletion and unlink/drop-unused behavior.

### 2. Identity and admin clarity — P0

- [x] Show the signed-in user and role in the sidebar and mobile header,
      alongside the existing Settings/Admin links and Sign out.
- [x] Expose `role` in `GET /api/v1/auth/users`.
- [x] Let admins promote/demote users and reset passwords.
- [x] Keep the last-admin protections and add tests for privilege escalation and
      self-demotion.

**Exit criteria:** the signed-in account is always identifiable; admins can
manage roles and credentials without touching the database.

### 3. Playback state and continuity — P1

- [x] Make playback progress per-user instead of global per torrent.
- [x] Add explicit watched/unwatched state instead of inferring completion from
      a time code.
- [x] Fix Continue Watching end detection, which currently compares seconds to
      bytes, and let users dismiss entries.
- [x] Add mark-watched/unwatched controls on media details and torrent details,
      plus dismiss controls in Continue Watching.
- [x] P1 player polish: playback speed, Picture-in-Picture, keyboard shortcuts,
      remembered volume/subtitle choice, and saving progress on `pagehide`.

**Exit criteria:** two users on the same torrent have independent progress;
finished items leave Continue Watching; watched state survives reloads.

### 4. Release hardening — P0, runs throughout

- [x] Add a manual smoke-test checklist covering login, playback, resume, watched
      state, library removal, admin changes, and mobile navigation.
- [x] Add an upgrade test from a 0.1.x database fixture, including the
      playback-state migration.
- [x] Accessibility and mobile pass: focus management, keyboard navigation,
      labels, contrast, responsive navigation, and player controls.
- [x] Keep API v1 additive only. Bump `API_VERSION` for additive changes and
      regenerate `openapi.json`.
- [x] Add `CHANGELOG.md` and update README/upgrade notes.
- [x] Release checks: formatting, Clippy, Rust tests, frontend tests and build,
      and OpenAPI diff.
- [ ] Docker image build and smoke test (phase 5).

## Suggested sequence

| Phase | Work | Exit criteria |
| --- | --- | --- |
| 0 | Scope, issue triage, playback migration design, changelog | 0.2 milestone and decisions recorded |
| 1 | Library lifecycle and real recent sorting | Remove/edit/sort work end-to-end; tests |
| 2 | User chip, admin roles, password reset | Account identity visible; admin tests green |
| 3 | Per-user progress, watched state, Continue Watching fix | Isolation and completion tests green |
| 4 | Player polish, upgrade test, accessibility, docs | Smoke checklist and migration test pass |
| 5 | RC and release | Tag, binaries, Docker image, release notes |

Rough size for one developer: **4–6 focused weeks**. If time gets tight, cut the
stretch items first (torrent engine controls, bulk actions), then admin password
reset. Do not cut the progress migration or the upgrade test.

## Stretch, only if the core is done

- Torrent pause/resume, recheck, and per-file priority if librqbit exposes them
  cleanly.
- Admin cache-usage indicator and cleanup action.
- MCP library tools for listing and removing media items.
- Playwright browser smoke tests. These are deliberately deferred: the HTTP
  integration suite already drives the real router, the SPA is component-tested,
  and real playback depends on browser codecs that are unreliable in headless
  browsers. Revisit if a browser-only regression slips through.

## Explicit non-goals for 0.2

- Transcoding or codec conversion
- Embedded subtitle extraction from MKV
- Native mobile applications
- Shared or household libraries
- RSS/watchlist automation
- API v2 or breaking `/api/v1` changes
- Full torrent-client behavior such as ratio rules, queues, and seeding schedules

## Risks and decisions

- **Progress migration:** decide whether legacy global progress rows become a
  fallback or are assigned to one user.
- **Deletion semantics:** removing a library item and removing an owned torrent
  are different actions; the UI must make that explicit.
- **Trait churn:** per-user progress touches `TorrentService`,
  `MockTorrentService`, MCP tools, and tests.
- **Pause/resume:** depends on librqbit’s API; timebox it and keep it out of the
  release-critical path.
- **E2E determinism:** use a mock torrent service or a deterministic fixture
  instead of relying on real peers.
