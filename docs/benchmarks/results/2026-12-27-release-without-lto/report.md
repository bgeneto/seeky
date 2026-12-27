# 2026-12-27 — release builds: size and speed without link-time optimization

| Field | Value |
|---|---|
| Work package / spec | Plan [`2026-12-26-release-without-lto`](../../../plans/2026-12-26-release-without-lto/plan.md) S1.2 / ADR-0108, SPEC-0001-R8 |
| Hypothesis | None. ADR-0108 turned LTO off because of the cost of a build and asked for its effect before the next release |
| Gate(s) | D1 (installer size), S1 and S2 (search) |
| Decision | Keep LTO off. No budget is missed |
| Commit | `c7187724`, both sides; the only difference is `CARGO_PROFILE_RELEASE_LTO=true` |
| Config hash | n/a: the same `app-cpu.json` on both sides, no ranking change |
| Hardware tier | T2: desktop, Intel Core Ultra 7 270K Plus, 64 GB, Windows 11 Pro; 12 of 24 processors at the lowest priority. Not T1 |

## 1. Setup

- **Corpus:** `sdc-s`, 8,950 files in the index, without PDFs and pictures. Text model of the application on the CPU.
- **Search:** `seeky-bench perf --suite search --stage <instant|hybrid> --query-cache cold --repetitions 2`, 644 queries, three
  rounds for each build and stage. The order of the builds changed in the second round. Both builds searched the same index.
- **Indexing:** `seeky-bench index`, two runs for each build, the second pair in the other order.
- Another person used the computer meanwhile. The tool marks such runs as not fit to verify a budget.

## 2. Results

| | Without LTO | With LTO | Budget |
|---|---:|---:|---:|
| NSIS installer | 11.43 MB | 11.69 MB | D1: 200 MB |
| MSI installer | 15.92 MB | 16.35 MB | D1: 200 MB |
| `seeky.exe` | 31.92 MB | 31.66 MB | |
| Build of the application | 228 s | 473 s | |

| Median of three rounds, ms | Without LTO, p50 / p95 | With LTO, p50 / p95 | Budget, p95 |
|---|---:|---:|---:|
| S1 Instant | 4.4 / 7.0 | 4.3 / 5.7 | 30 |
| S2 Hybrid | 13.2 / 15.4 | 12.8 / 14.6 | 120 |

The p95 of the single rounds: Instant 7.8, 7.0, 5.7 without LTO and 7.8, 5.5, 5.7 with it; Hybrid 15.4, 15.0, 17.4 and 14.6, 14.3, 16.1.

| Indexing, s | Without LTO | With LTO |
|---|---:|---:|
| First pair | 273.5 | 245.7 |
| Second pair, other order | 199.0 | 203.7 |

## 3. Analysis

- The program is 0.8 % larger without LTO, and the installers are 2 to 3 % smaller, because they compress it.
- LTO had the lower p95 of Hybrid in all three rounds, by 0.7 to 1.3 ms. That is about 1 % of the budget. For Instant the rounds do not agree.
- Indexing shows no difference that this measurement can tell: the two runs of one build differ more than the two builds.

What these numbers do not prove: nothing was measured on T1, on Linux, or with PDFs, OCR, or the reranker.

## 4. Decision and follow-ups

ADR-0108 stays as it is. S1 to S3 of the finished search were measured on T1-emulated without LTO in
[`2026-12-27-search-plan-end`](../2026-12-27-search-plan-end/report.md) and hold.
S5 is missed there; it was not measured here.

## 5. Reproduction

Build `seeky-bench` and `npm run tauri build -- --bundles nsis,msi` once as they are and once with `CARGO_PROFILE_RELEASE_LTO=true`, then
run the commands of section 1. The raw records are not committed.
