# Changelog

Notable changes to Seeky. Everything up to 2026-12-04 (0.1.0 through the
0.6.x releases and the 0.7.0 development) is in the
[archived changelog](docs/archive/changelog/2026-12-04-changelog.md).

**Writing entries** ([`AGENTS.md`](AGENTS.md) §8): add one under
**Unreleased** in the same commit as the change, for anything a user,
contributor, or agent would notice. Keep each entry to **one to three
lines** that say what changed for the reader; the why, the evidence, and
the details belong in the plan, the commit, or the benchmark report, which
the entry may link. Pure internal refactors need no entry.

**Releasing and size:** at a release, the maintainer moves the Unreleased
entries under the version and its date. When this file passes about 300
lines, the oldest released versions move to
[`docs/archive/changelog/`](docs/archive/changelog/).

## Unreleased

### Added

- `tools/plan-status` lists plans, shows one plan's steps with the commits
  that completed them (`plan_status.py <slug>`), flags stale plans, and
  validates every plan in CI (`--check`).

### Changed

- Development is now plan-driven: substantial changes start from an
  approved plan in `docs/plans/`, recorded step by step so any agent can
  resume it ([ADR-0059](docs/adr/0059-plan-driven-change-process.md)).
- The changelog was archived and restarted with a size rule; older entries
  are in `docs/archive/changelog/`.
