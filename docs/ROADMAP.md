# Roadmap

Status: pre-release. The first stable release is 0.1.0; its tag is
intentionally deferred until the hardening workstream below is done.
Releases are cut by release-please (which owns versions and
`CHANGELOG.md`); a stable release publishes only when a maintainer
pushes the `vX.Y.Z` tag manually. Run `docs/SMOKE_TESTS.md` before
tagging.

The previous feature work — library remove/edit and date sorting,
signed-in user and role display, admin role and password management,
per-user playback progress with watched state, player polish, and the
schema v2 migration — is already in the code and ships with 0.1.0.
What remains is below.

## 1. First-stable hardening

- Run the full manual smoke checklist in `docs/SMOKE_TESTS.md`
  (login, playback, resume, watched state, library removal, admin
  changes, mobile navigation).
- Build the Docker image and smoke-test it (CI does not build the
  `Dockerfile`).
- Re-verify the upgrade path from a 0.1.x database (schema v2
  migration, per-user playback progress) against the release build.
- Land the release-please release PR, then push the `v0.1.0` tag
  manually.

**Exit criteria:** smoke checklist green, Docker image runs, and the
`v0.1.0` tag is published.

## 2. Library UX consistency

- Add consistent empty, loading, and error states for library
  actions.
- Add bulk selection and removal in the media library.

**Exit criteria:** library actions show consistent empty, loading,
and error states, and items can be removed in bulk from the browser.
