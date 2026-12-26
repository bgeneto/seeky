# ADR-0082 — Configurable desktop search result limit

- **Status:** Accepted (maintainer directive, 2026-12-07); [ADR-0111](0111-the-screen-says-what-happened.md) adds "Show more"; the setting is for the first rows
- **Date:** 2026-12-07
- **Related:** [ADR-0012](0012-two-themes-minimal-ui-en-pt.md),
  [SPEC-0014-R113](../specs/SPEC-0014-desktop-experience.md),
  [SPEC-0002 §10.4.6](../specs/SPEC-0002-engine-api.md),
  [plan](../plans/2026-12-07-desktop-search-limit/plan.md)

## Context

The desktop requests 24 hits per interactive search. The engine accepts
interactive limits from 1 through 50. Users can trade a shorter list for
more matches without changing the query or filters.

## Decision

Settings › Preferences › Search and indexing exposes a native range input
from 10 through 50 in increments of one. The desktop keeps 24 as its default
and uses it when the saved value is missing or outside the supported range.
It saves a decimal integer as the local UI preference
`seeky.ui.searchLimit.v1`.

The current value becomes the limit of each newly started search session
through the existing typed `start_search` request. Moving the slider updates
the preference only. The engine remains responsible for the results and may
return fewer hits than requested.

## Consequences

The desktop can request more or fewer results within its existing engine
contract. The preference store provides its normal in-memory fallback
when local storage is unavailable. The request remains compatible with
existing versions of the search transport and engine settings.

## Alternatives considered

| Option | Outcome |
|---|---|
| Trim the displayed results | The engine would still produce and send the larger result set. |
| Store the cap in the engine settings | Keeping a desktop view preference in the webview avoids a new engine command and persisted engine field. |

## Evidence

The desktop integration tests named by SPEC-0014-R113 verify the request,
the displayed count, and persistence across app mounts.
