# SPEC-0017 — Local diagnostics: logs, startup record, crash capture

| Field | Value |
|---|---|
| Status | Accepted (maintainer direction, 2026-12-03, ADR-0029). v0.4 Settings navigation accepted by the maintainer on 2026-12-07. |
| Version | 0.7 ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6: R18), accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation); 0.6 (ADR-0097: R10 and the startup record while the index is being counted, accepted (delegated: llm:claude-opus-5-6@revision-unavailable, 2026-12-23, ADR-0029)) |
| Owner | maintainer |
| Phase / work packages | Phase 8 — WP-8.6 |
| Crates touched | `apps/desktop/src-tauri` (subscriber, file writer, panic hook, commands); `seeky-engine` (startup record, periodic summaries, stall warnings — events only, no subscriber); `seeky-core` (record types); frontend (Settings diagnostics actions, en/pt) |
| Governing docs | vision §5.3 ("Logs are local, rotating, and redacted"), P3, P4; ADR-0012 (diagnostics surface); ADR-0022 (licenses); ADR-0025 (tier stated in diagnostics); ADR-0045 (history never logged); SPEC-0002 §9.5.3 (engine installs no subscriber); SPEC-0005-R9; SPEC-0006-R13; SPEC-0012-R3 |
| Benchmark gates | S1–S3, I1 must not regress beyond their CI with logging on (§6.2) |

## 1. Problem and goal

The installed app writes no logs. The engine emits `tracing` spans and about
54 info/warn/error events, but the desktop shell never installs a
subscriber, so every one is discarded (field gap F4, plan §16). A real
install showed semantic coverage stuck at 0.7 % (F2) with no trace of why;
debugging it took a read of the live database. Users run Seeky on many CPUs,
GPUs, NPUs, and OS builds; without a local record of the hardware, the
chosen provider, errors, and throughput, field bugs cannot be diagnosed.

Goal: every install keeps a local, rotating, redacted log the user can open
or copy into a bug report. Each session records the hardware and software it
ran on; panics are captured; indexing writes periodic throughput summaries
and warns when it stalls. Nothing is ever sent anywhere (P3).

## 2. Scope

- **In:** shell subscriber and rotating file writer; redaction; level
  control; startup record; panic capture; periodic indexing and search
  performance summaries; stall warnings; stable-key UI error logging;
  "Open logs folder" and "Copy diagnostics" in Settings › Diagnostics.
- **Out:** any upload, telemetry, or crash reporting service (P3, never);
  native crash dumps from foreign code (ONNX Runtime, PDFium) — left to the
  OS (§7 Q2); a log viewer inside the app; an opt-in to unredacted paths
  (§7 Q1); `seeky-bench` logging (it keeps its own records, SPEC-0003).

## 3. Requirements (EARS)

| ID | Requirement | Verification | Status |
|---|---|---|---|
| SPEC-0017-R1 | When the desktop app starts, the shell shall install one `tracing` subscriber that writes events at the configured level (§4.2) to a log file in the platform app-log directory (§4.1), before the engine opens. | integration test `subscriber_writes_engine_events_to_the_log_file` | Implemented (WP-8.6) |
| SPEC-0017-R2 | The log writer shall not block the emitting thread: events go through a bounded non-blocking channel, and when it is full, events are dropped and counted, and the count is written once space returns. | unit `full_channel_drops_and_reports_the_count` | Implemented (WP-8.6) |
| SPEC-0017-R3 | The shell shall rotate log files daily and at 10 MiB, keep at most 7 days, and keep the log directory at or below 50 MiB total, deleting the oldest files first. | unit `rotation_by_size_and_day`; unit `total_cap_deletes_oldest_first` | Implemented (WP-8.6) |
| SPEC-0017-R4 | No log line shall contain document text, passage text, OCR output, query text, search-history entries, snippet text, a file name, a relative or absolute user path, the data-directory path, a user name, or a host name. | integration `full_session_log_contains_no_sentinels` (sentinel corpus: index, search, OCR-less PDF, rename, failing file; every line scanned) | Implemented (WP-8.6) |
| SPEC-0017-R5 | The file writer shall redact, as defense in depth, any absolute path or path under a registered root that reaches it, replacing it with `<path:XXXXXXXX>` (first 8 hex of a BLAKE3 keyed hash with a per-install random key stored in the data directory), keeping only the extension; the same path maps to the same token within one install. | unit `paths_are_replaced_by_stable_keyed_tokens`; unit `windows_unc_and_posix_paths_are_all_caught` | Implemented (WP-8.6) |
| SPEC-0017-R6 | The default level shall be `info` for Seeky crates and `warn` for dependencies; `SEEKY_LOG` (a `target=level` directive list, §4.2) shall override it, and the "Detailed logging" switch in Settings › Diagnostics shall set `debug` for Seeky crates for the current run only. | unit `default_and_env_filter_levels`; unit `detailed_logging_switch_raises_seeky_to_debug_for_the_run`; component `logs_block_renders_switch_and_actions_en`, `logs_block_renders_switch_and_actions_pt` | Implemented (WP-8.6) |
| SPEC-0017-R7 | When the engine opens, it shall emit one `startup` event at `info` with exactly the §4.3 fields. | unit `startup_record_has_exactly_the_documented_fields` | Open (partial, WP-8.6: 25 §4.3 fields; `quality_tier` and `ui_locale` are still omitted, D-0204, D-0208. `fc1636c1` supplies basic hardware before runtime provisioning and renders unavailable adapter probes as `unknown`.) |
| SPEC-0017-R8 | When a model loads, a provider is chosen or refused, the governor mode or power state changes, or a generation is begun, promoted, or collected, the engine shall emit one `info` event naming the change with public identifiers only (model id, revision, variant, provider, refusal reason, generation id). | unit per transition, `transition_events_are_emitted_once` | Implemented (WP-8.6) |
| SPEC-0017-R9 | When any thread panics, the shell's panic hook shall write the panic message (redacted per R5), source location, and thread name synchronously to `crash-<UTC timestamp>.log` in the log directory and emit an `error` event, then call the previous hook. | integration `panic_writes_a_crash_file_before_unwinding` (child process) | Implemented (WP-8.6) |
| SPEC-0017-R10 | While any lane has pending or in-flight work, and at most every 60 s, the engine shall emit an `index.summary` event with, per lane: pending, in flight, failed, jobs and passages settled in the interval, rate per second; plus coverage (passages embedded/total per active generation), governor mode, power state, and process RSS. (v0.6, ADR-0097) While the coverage of the active generation is `counting` (SPEC-0006-R65), the event shall say so instead of a coverage, and shall report no settled passages for an interval that starts or ends then. | unit `summary_cadence_and_fields` (fake clock); unit `summary_names_an_index_that_is_being_counted` | Implemented (WP-8.6) |
| SPEC-0017-R11 | Every 15 min of a session with searches, and at shutdown, the engine shall emit a `search.summary` event with the count of searches and p50/p95 per emitted stage (Instant, Hybrid, Refined, Reranked) and the count of failures, from the counts and durations SPEC-0002 telemetry already carries. | unit `search_summary_percentiles` | Implemented (WP-8.6) |
| SPEC-0017-R12 | If the active generation has passages without vectors and no semantic job is pending, in flight, or in backoff for them while the governor is not paused, then the engine shall emit one `warn` `index.stall` event naming the generation and the count of files concerned, and shall not repeat it until the count changes. | integration `unembedded_backlog_without_jobs_warns_once` (seeds the F2 state with the backfill disabled by a test hook) | Implemented (WP-8.6) |
| SPEC-0017-R13 | If a registered root has never completed a walk 5 min after it was added and indexing is not paused, then the engine shall emit one `warn` `index.root_unscanned` event with the root's token (R5). | unit with a fake clock | Implemented (WP-8.6) |
| SPEC-0017-R14 | The shell shall offer a command `log_ui_event(level, key)` that accepts only a known stable error key (the en catalog's `errors.*` and `folders.notice.*` keys) and writes it; any other key is rejected and nothing is written. | unit `ui_event_accepts_only_catalog_keys` | Implemented (WP-8.6) |
| SPEC-0017-R15 | Settings › Diagnostics shall expose at the top of the page "Open logs folder" (reveal only, SPEC-0014-R52 rules) and "Copy diagnostics", which copies to the clipboard the latest startup record, the latest summaries, and the last 200 `warn`/`error` lines, all already redacted; both strings in en and pt. | component `logs_block_renders_switch_and_actions_en`, `logs_block_renders_switch_and_actions_pt`, `open_logs_folder_failure_shows_an_alert`; manual check both themes | Implemented (WP-8.6; component tests in `apps/desktop/tests/unit/settings-logs.test.ts`, unit `diagnostics_text_carries_the_latest_records_and_last_warnings`; the manual both-theme check is owed) |
| SPEC-0017-R16 | No Seeky code shall send a log, crash file, or diagnostics text over the network. | inspection (§6.3) | Implemented (WP-8.6; inspected 2026-12-03: the only network code is `seeky-provision`'s GET-only download transport, which sends no body; the UI makes no network call; logs leave only through "Copy diagnostics" to the local clipboard) |
| SPEC-0017-R17 | When a root's watcher becomes degraded, the engine shall emit one `warn` `watcher.state_changed` event per transition with the root id, the typed kind, the partial flag, and the occurrence count; repeated errors of the same kind log at `debug`; recovery emits `info` `watcher.recovered`; a scheduled fallback reconcile emits `info` `watcher.fallback_reconcile` and a rescan emits `info` `watcher.rescan`, each at most once a minute per root; a restarted watch worker emits `warn` `watcher.worker_restarted`. None of these events carries a path (R4). | unit `watcher_issue_logs_once_without_paths`, `watcher_events_carry_no_paths`, `watcher_log_throttle_allows_one_event_per_minute_per_root` | Implemented (ADR-0092 Proposed, plan `2026-12-09-watcher-safety-and-health-issues`) |
| SPEC-0017-R18 | While indexing runs in the default mode on a processor with two or more kinds of cores, `index.summary` shall also carry, for each lane, the share of its samples on efficient cores in the interval (SPEC-0007-R78), and one `info` event shall say when the engine names the cores with CPU Sets. Neither shall name the processor. (v0.7, ADR-0125) | unit `summary_carries_the_share_on_efficient_cores` | Implemented (v0.7, plan 2026-12-27 S3.4) |

## 4. Interfaces

### 4.1 Location and format

- Directory: Tauri's `app_log_dir()` (`%LOCALAPPDATA%\ai.seeky.desktop\logs`
  on Windows, `~/Library/Logs/ai.seeky.desktop` on macOS,
  `$XDG_DATA_HOME/ai.seeky.desktop/logs` on Linux).
- Files: `seeky.<YYYY-MM-DD>[.N].log`, UTF-8, one event per line:
  `<RFC 3339 UTC ms> <LEVEL> <target> <span path>: <message> k=v …`.
- Key file for R5: `<data dir>/log-key` (32 random bytes, created once).

### 4.2 Level control

`SEEKY_LOG` is a comma-separated `target=level` list with an optional bare
default level (`tracing_subscriber::filter::Targets` syntax; targets match by
prefix). Default: `warn,seeky=info` (every `seeky*` target at `info`). An
unparsable value keeps the default. `EnvFilter` was not used: its
`env-filter` feature adds a crate the lock does not have (D-0203).

### 4.3 Startup record (`startup` event fields)

`app_version`, `build_profile`, `git_commit` (when the build provides it),
`os`, `os_version`, `arch`, `cpu_isa`, `physical_cores`, `logical_cores`,
`ram_total_mb`, `ram_available_mb`, `gpus` (vendor, discrete, index),
`npus` (vendor, public device name, driver version), `power`,
`ort_version`, `providers` (availability and refusal reason each),
`provider_policy`, `quality_tier` (ADR-0025), `models` (role, id, revision,
variant, precision, provider), `store_schema_version`, `roots` (count),
`files` (count), `passages` (count), `coverage` (embedded/total, or `counting`
while the engine still counts them; v0.6, ADR-0097),
`ui_locale`, `data_dir_free_mb`. Hardware fields come from the existing
`HardwareProfile` (SPEC-0012-R3: no serial, host, account, or path); RAM
comes from the OS memory query.

### 4.4 Dependencies (ADR-0022)

`tracing-subscriber` (MIT; already in the workspace, `fmt` feature in the
shell). The rotating writer is in-tree (`tracing-appender` has no size cap
for R3). `blake3` and `getrandom` for R5's keyed tokens, `fs4` for R7's
free-disk read, and `windows-version` for R7's Windows OS version are all
already in the lock (MIT OR Apache-2.0 / CC0). No crate new to the lock.

## 5. Behavior details

- The subscriber is the shell's (SPEC-0002 §9.5.3 keeps it out of the
  engine). Engine crates only emit events; the new summaries and warnings
  are events in `seeky-engine`.
- Redaction order: field values are formatted, then R5 runs on the whole
  line, then the line is queued. R4 is the primary rule (nothing sensitive is
  emitted); R5 catches mistakes.
- Health and progress payloads sent to the UI are unchanged by this spec;
  "Copy diagnostics" reads only log lines, never health payload text. Since
  v0.5 the health payload carries typed issues (SPEC-0014-R36), not raw
  error strings.
- A failure to create the log directory or file leaves the app running with
  logging off and one stderr line; it never blocks startup.
- Shutdown flushes the writer within the existing shutdown budget.

## 6. Acceptance

### 6.1 Tests

Write first: R1, R4, R5, R9, R12 (the field-bug guards), then the rest as
listed in §3. The R4 sentinel test runs a full hardware-free session through
the real subscriber and file writer into a temporary directory.

The desktop component tests open Settings › Diagnostics in both locales and
exercise the session logging switch and log actions with mocked IPC. The
actions are reachable without expanding a technical section.

| Test | Layer | Requirements |
|---|---|---|
| `watcher_issue_logs_once_without_paths`, `watcher_events_carry_no_paths`, `watcher_log_throttle_allows_one_event_per_minute_per_root` | unit | R17 |

### 6.2 Benchmark gates

| Gate | Dataset/split | Tier | Threshold | Baseline report |
|---|---|---|---|---|
| I1, S1–S3 | `sdc-smoke` dev | T0 | logging on (`info`) within the CI of logging off | new report, same commit |

### 6.3 Inspection

- No engine crate installs a subscriber; only the shell does.
- No network call takes a log, crash file, or diagnostics text (R16).
- Every new user-facing string is in en and pt.

## 7. Risks and open questions

| ID | Question | Default until decided | Decides |
|---|---|---|---|
| Q1 | Offer an opt-in "include file paths" for a support session? | No: paths are always tokens; vision §5.3 says "by default", so it may be added later | Maintainer |
| Q2 | Capture native crashes (minidumps) from ONNX Runtime or PDFium? | No: rely on OS error reporting; revisit if field crashes are reported | Maintainer |
| Q3 | Are 7 days / 50 MiB the right retention? | Yes, provisional; adjust by decision-log entry | Agent, recorded |

Risk: a summary event that names a path by mistake. Mitigated by R4's
sentinel test over every event and R5's writer-side redaction.

## 8. Changelog

| Version | Date | Change |
|---|---|---|
| 0.1 | 2026-12-02 | Initial draft (field gap F4, plan §16) |
| 0.1 | 2026-12-03 | Accepted by the maintainer in chat (ADR-0029, D-0202); no text change |
| 0.2 | 2026-12-03 | R6 and §4.2: `SEEKY_LOG` uses `Targets` syntax, not `EnvFilter` (no new crate); §4.4: in-tree rotating writer, `blake3`/`getrandom` from the lock (D-0203). No behavior already implemented changes |
| 0.2 | 2026-12-03 | Status only: R4, R6, R8, R10, R11, R13–R16 Implemented (WP-8.6); R6 names the switch's unit test; no requirement text change |
| 0.2 | 2026-12-03 | Status and §4.4 only: R7 adds `git_commit`, `os_version`, `ram_total_mb`, `ram_available_mb`, `ort_version`, `store_schema_version`, and `data_dir_free_mb` (leaving only `quality_tier` and `ui_locale` open, D-0208); §4.4 notes `fs4` and `windows-version` from the lock |
| 0.3 | 2026-12-05 | **ADR-0071 (plan `2026-12-05-memory-footprint-and-pressure-liveness`, S1.2):** adds redacted `memory_pressure.entered`, `memory_pressure.relief`, and `memory_pressure.resumed` structured diagnostic events (counts, MB, stage, and reason only — zero paths or document content). |
| 0.2 | 2026-12-03 | R7 evidence only: `fc1636c1` reads basic hardware before ONNX Runtime provisioning and records unavailable adapter probes as `unknown`; the requirement stays open. |
| 0.4 | 2026-12-07 | R6 and R15 locate the session logging switch and local log actions on Settings › Diagnostics. The actions use the existing redaction and clipboard contract. |
| 0.5 | 2026-12-09 | **ADR-0092 (plan `2026-12-09-watcher-safety-and-health-issues`, S1.2):** adds R17 (Implemented), the path-free `watcher.state_changed`, `watcher.recovered`, `watcher.rescan`, `watcher.fallback_reconcile`, and `watcher.worker_restarted` events. |
| 0.6 | 2026-12-23 | **ADR-0097 (plan `2026-12-22-large-index-responsiveness`, S3.1):** R10 and §4.3: the summary and the startup record say that the coverage is still being counted, and the summary reports no settled passages for such an interval. |
| 0.7 | 2026-12-27 | Adds R18: `index.summary` carries the share of the samples on efficient cores ([ADR-0125](../adr/0125-the-default-is-economical-and-full-speed-is-fast.md), plan `2026-12-27-economical-and-full-speed-modes`, step S2.6). Accepted (delegated: llm:claude-sonnet-5-6@revision-unavailable, 2026-12-27, ADR-0029; same-model-family limitation) |
