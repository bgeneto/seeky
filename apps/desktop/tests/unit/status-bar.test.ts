// SPEC-0014-R101: the v2 status bar is a pure projection of v2 engine data.
// One test per state of the spec's fixed order, one for the order between them,
// and one proving the bar never shows a path or a count the engine did not
// report. The projection returns a catalog key and the engine's own counts, so
// each test renders it the way the footer does, through the real catalogs.
import assert from "node:assert/strict";
import { describe, test } from "node:test";

import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import {
  governorView,
  indexIssueView,
  statusBarView,
  type StatusBarInput,
  type StatusBarView,
} from "../../src/indexing/status.ts";
import { createI18n, type Catalog } from "../../src/i18n/messages.ts";
import type { LaneStatus } from "../../src/api/types.ts";
import type {
  HealthIssue,
  IndexHealth,
  IndexProgress,
} from "../../src/types.ts";
import {
  sampleCoverage,
  sampleGovernor,
  sampleHealthIssue,
  sampleIndexStatus,
  sampleRoot,
} from "./folders-fixtures.ts";

const catalogs = { en: en as Catalog, pt: pt as Catalog };
const i18n = (locale: "en" | "pt") => createI18n({ locale, catalogs });

/**
 * A truncated ratio as the footer shows it: locale-formatted at the one
 * decimal `displayRatio` keeps, never rounded up to 100 % (R32).
 */
function percent(locale: "en" | "pt", ratio: number): string {
  return i18n(locale).number(ratio, {
    style: "percent",
    maximumFractionDigits: 1,
  });
}

/** Renders a view exactly as the footer does. */
function barText(view: StatusBarView, locale: "en" | "pt" = "en"): string {
  const t = i18n(locale);
  const values =
    view.percent === null
      ? view.values
      : { ...view.values, pct: percent(locale, view.percent) };
  return t.t(view.key, values);
}

/** Health with no issue and no error, so the idle states are reachable. */
const CLEAN: IndexHealth = {
  indexing: false,
  watching: true,
  watched_roots: 1,
  pending: 0,
  last_indexed_at: 1_700_000_000,
  current_file: null,
  skipped: 0,
  errors: 0,
  issues: [],
};

function lane(overrides: Partial<LaneStatus>): LaneStatus {
  return {
    lane: "fast",
    pending: 0,
    in_flight: 0,
    failed: 0,
    throughput_per_s: 0,
    eta_s: null,
    paused: null,
    ...overrides,
  };
}

/** Every lane idle unless a test overrides one. */
function idleLanes(semantic: Partial<LaneStatus> = {}): LaneStatus[] {
  return [
    lane({ lane: "fast" }),
    lane({ lane: "semantic", ...semantic }),
    lane({ lane: "visual" }),
  ];
}

/** One bar input over the shared fixtures, with the defaults a test needs. */
function barInput(overrides: Partial<StatusBarInput> = {}): StatusBarInput {
  return {
    status: sampleIndexStatus({ lanes: idleLanes() }),
    coverage: [],
    health: CLEAN,
    roots: [sampleRoot()],
    documents: 12,
    ...overrides,
  };
}

describe("status bar (SPEC-0014-R101)", () => {
  test("status_bar_reindex_names_the_root_only", () => {
    // State 1: an explicit root reindex. The bar names the root and nothing
    // else: `progress.file` is a path inside the root, and neither the path nor
    // the file's name may become copy.
    const root = sampleRoot({
      id: "root-1",
      path: "C:\\Users\\example\\Documents",
    });
    const progress: IndexProgress = {
      phase: "scanning",
      current: 3,
      total: 8,
      file: "C:\\Users\\example\\Documents\\notes\\draft.txt",
      message: "engine detail that is never copy",
    };
    const view = statusBarView(barInput({ progress, roots: [root] }));

    assert.equal(view.state, "reindex");
    assert.equal(view.dot, "busy");
    assert.equal(view.key, "status.reindexingFolder");
    assert.equal(view.values.folder, "Documents");
    assert.equal(barText(view), "Reindexing Documents");
    assert.equal(barText(view, "pt"), "Reindexando Documents");
    // The existing phase bar keeps the progress counts.
    assert.equal(view.barPercent, 37);
    assert.equal(view.percent, null);
    assert.doesNotMatch(barText(view), /draft|notes|\\|\//);

    // The scope the caller asked for names the root while its call is in
    // flight, which is what the engine's empty `file` leaves.
    const scoped = statusBarView(
      barInput({
        progress: { ...progress, file: "" },
        pendingScope: "root-1",
        roots: [root],
      }),
    );
    assert.equal(barText(scoped), "Reindexing Documents");

    // With nothing naming a root the bar still says what runs, and shows no
    // name it cannot vouch for.
    const unnamed = statusBarView(
      barInput({ progress: { ...progress, file: "" }, roots: [] }),
    );
    assert.equal(unnamed.state, "reindex");
    assert.equal(barText(unnamed), "Reindexing");
    assert.equal(barText(unnamed, "pt"), "Reindexando");

    // A root at a drive root has no last segment; the bar never falls back to
    // the path itself.
    const drive = statusBarView(
      barInput({
        progress: { ...progress, file: "" },
        pendingScope: "root-1",
        roots: [sampleRoot({ id: "root-1", path: "C:\\" })],
      }),
    );
    assert.equal(barText(drive), "Reindexing C:");
    assert.doesNotMatch(barText(drive), /[\\/]/);
  });

  test("status_bar_paused_is_neutral_with_remaining_count", () => {
    // State 2: paused with jobs pending is a neutral dot, never a busy one,
    // and the count is the sum of the lanes' own pending counts.
    const view = statusBarView(
      barInput({
        status: sampleIndexStatus({
          governor: sampleGovernor({ mode: "paused" }),
          lanes: idleLanes({ pending: 12, in_flight: 0 }).map((entry) =>
            entry.lane === "fast" ? { ...entry, pending: 5 } : entry,
          ),
        }),
      }),
    );

    assert.equal(view.state, "paused");
    assert.equal(view.dot, "neutral");
    assert.equal(view.values.count, 17);
    assert.equal(barText(view), "Indexing paused · 17 remaining");
    assert.equal(barText(view, "pt"), "Indexação pausada · 17 pendentes");
    assert.equal(view.barPercent, null);
    assert.equal(view.percent, null);

    // D19: paused with nothing pending falls through to the idle states.
    const drained = statusBarView(
      barInput({
        status: sampleIndexStatus({
          governor: sampleGovernor({ mode: "paused" }),
          lanes: idleLanes(),
        }),
      }),
    );
    assert.equal(drained.state, "ready");
    assert.equal(barText(drained), "12 files searchable");
  });

  test("status_bar_scanning_shows_the_checked_count", () => {
    // State 3: a walking reconcile shows the engine's checked count, and a
    // journal replay has none, so it shows none.
    const walking = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: idleLanes(),
          reconcile: { walking: { scanned: 1452 } },
        }),
      }),
    );

    assert.equal(walking.state, "scanning");
    assert.equal(walking.dot, "busy");
    assert.equal(walking.values.scanned, 1452);
    assert.equal(
      barText(walking),
      `Scanning folders · ${i18n("en").number(1452)} checked`,
    );
    assert.equal(
      barText(walking, "pt"),
      `Verificando pastas · ${i18n("pt").number(1452)} verificados`,
    );
    assert.equal(walking.barPercent, null);

    const replay = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: idleLanes(),
          reconcile: { journal_replay: { since: 1_700_000_000 } },
        }),
      }),
    );
    assert.equal(replay.state, "scanning");
    assert.equal(barText(replay), "Scanning folders");
    assert.equal(replay.values.scanned, undefined);
  });

  test("status_bar_fast_lane_shows_remaining_files", () => {
    // State 4: the fast lane's own pending count, in both plural forms.
    const view = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [
            lane({ lane: "fast", pending: 37, in_flight: 2 }),
            lane({ lane: "semantic" }),
            lane({ lane: "visual" }),
          ],
        }),
      }),
    );

    assert.equal(view.state, "fast");
    assert.equal(view.dot, "busy");
    assert.equal(view.values.pending, 37);
    assert.equal(barText(view), "Indexing files · 37 remaining");
    assert.equal(barText(view, "pt"), "Indexando arquivos · 37 pendentes");

    const single = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [lane({ lane: "fast", pending: 1, in_flight: 1 })],
        }),
      }),
    );
    assert.equal(barText(single, "pt"), "Indexando arquivos · 1 pendente");
    assert.equal(single.barPercent, null);
  });

  test("status_bar_ocr_shows_page_progress", () => {
    // State 5: the semantic lane's OCR activity (SPEC-0007-R49) reports the
    // page of the current file; the engine's rate and pending count stay real.
    const view = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [
            lane({ lane: "fast" }),
            lane({
              lane: "semantic",
              pending: 9,
              in_flight: 1,
              throughput_per_s: 0,
              activity: { stage: "ocr", page: 3, total_pages: 120 },
            }),
          ],
        }),
      }),
    );

    assert.equal(view.state, "ocr");
    assert.equal(view.dot, "busy");
    assert.equal(view.values.page, 3);
    assert.equal(view.values.total, 120);
    assert.equal(barText(view), "Running OCR · page 3/120 (9 files left)");
    assert.equal(
      barText(view, "pt"),
      "Executando OCR · página 3/120 (9 arquivos restantes)",
    );

    // Absent activity (every install until the engine reports it, S4.3) and a
    // stage that is not OCR fall through to the embedding state instead of
    // rendering an empty page count.
    for (const activity of [
      undefined,
      null,
      { stage: "extracting" as const },
      { stage: "ocr" as const, page: 3, total_pages: 0 },
    ]) {
      const fallback = statusBarView(
        barInput({
          status: sampleIndexStatus({
            lanes: [
              lane({ lane: "fast" }),
              lane({ lane: "semantic", pending: 9, in_flight: 1, activity }),
            ],
          }),
        }),
      );
      assert.equal(fallback.state, "embedding");
      assert.doesNotMatch(barText(fallback), /OCR|page/);
    }
  });

  test("status_bar_embedding_shows_truncated_coverage", () => {
    // State 6: the summed passage ratio, truncated as R32 requires, so a value
    // below 100 % never reads as 100 %.
    const view = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [
            lane({ lane: "fast" }),
            lane({ lane: "semantic", pending: 9, in_flight: 1 }),
          ],
        }),
        coverage: [
          sampleCoverage({ passages_total: 1000, passages_embedded: 999 }),
        ],
      }),
    );

    assert.equal(view.state, "embedding");
    assert.equal(view.dot, "busy");
    assert.equal(view.percent, 0.999);
    assert.equal(view.barPercent, 99);
    assert.equal(barText(view), "Semantic indexing · 99.9% (9 files left)");
    assert.equal(
      barText(view, "pt"),
      `Indexação semântica · ${percent("pt", 0.999)} (9 arquivos restantes)`,
    );
    assert.doesNotMatch(barText(view), /100/);

    // The sum of the roots' counts, not the mean of their ratios.
    const summed = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [lane({ lane: "semantic", pending: 1, in_flight: 1 })],
        }),
        coverage: [
          sampleCoverage({
            root_id: "root-1",
            passages_total: 200,
            passages_embedded: 100,
          }),
          sampleCoverage({
            root_id: "root-2",
            passages_total: 500,
            passages_embedded: 250,
            coverage: 0.5,
          }),
        ],
      }),
    );
    assert.equal(summed.percent, 0.5);
    assert.equal(summed.barPercent, 50);
    assert.equal(barText(summed), "Semantic indexing · 50% (1 file left)");
  });

  test("status_bar_embedding_without_coverage_omits_the_percentage", () => {
    // State 6 without a measurable root: no percentage and no separator.
    for (const coverage of [
      [],
      null,
      [sampleCoverage({ generation_id: null, passages_total: 0 })],
      [sampleCoverage({ passages_total: 0, passages_embedded: 0 })],
    ]) {
      const view = statusBarView(
        barInput({
          status: sampleIndexStatus({
            lanes: [lane({ lane: "semantic", pending: 9, in_flight: 1 })],
          }),
          coverage,
        }),
      );
      assert.equal(view.state, "embedding");
      assert.equal(view.key, "status.embeddingPending");
      assert.equal(view.percent, null);
      assert.equal(view.barPercent, null);
      assert.equal(barText(view), "Semantic indexing · 9 files left");
      assert.equal(
        barText(view, "pt"),
        "Indexação semântica · 9 arquivos restantes",
      );
      // One separator between the label and the count, and no percentage.
      assert.equal(barText(view).match(/·/g)?.length, 1);
      assert.doesNotMatch(barText(view), /%/);
    }
  });

  test("status_bar_embedding_while_counting_omits_the_percentage", () => {
    // SPEC-0014-R101: a folder that is still being counted would be missing
    // from the sum, so the others alone give no percentage either.
    const coverage = [
      sampleCoverage({ root_id: "root-1" }),
      sampleCoverage({
        root_id: "root-2",
        passages_total: 0,
        passages_embedded: 0,
        coverage: 0,
        counting: true,
      }),
    ];
    const view = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [lane({ lane: "semantic", pending: 9, in_flight: 1 })],
        }),
        coverage,
      }),
    );
    assert.equal(view.key, "status.embeddingPending");
    assert.equal(view.percent, null);
    assert.equal(view.barPercent, null);
    assert.equal(barText(view), "Semantic indexing · 9 files left");
  });

  test("status_bar_idle_shows_issue_or_searchable_count", () => {
    // State 7: an idle index with a recorded issue keeps the issue copy.
    const issue = statusBarView(
      barInput({ health: { ...CLEAN, issues: [sampleHealthIssue()] } }),
    );
    assert.equal(issue.state, "issue");
    assert.equal(issue.dot, "issue");
    assert.equal(barText(issue), "Indexing needs attention");

    // State 8: caught up, with the engine's document count, and a ready dot
    // only once documents exist.
    const ready = statusBarView(barInput());
    assert.equal(ready.state, "ready");
    assert.equal(ready.dot, "ready");
    assert.equal(ready.values.count, 12);
    assert.equal(barText(ready), "12 files searchable");
    assert.equal(barText(ready, "pt"), "12 arquivos pesquisáveis");
    assert.equal(ready.barPercent, null);

    const empty = statusBarView(barInput({ documents: 0 }));
    assert.equal(empty.dot, "neutral");
    assert.equal(barText(empty), "0 files searchable");

    // A count that outlived its documents never turns into an issue.
    const errors = statusBarView(barInput({ health: { ...CLEAN, errors: 2 } }));
    assert.equal(errors.state, "issue");
  });

  test("status_bar_follows_the_state_order", () => {
    // Several states can hold at once; R101 fixes which one wins.
    const busyLanes = [
      lane({ lane: "fast", pending: 4, in_flight: 1 }),
      lane({
        lane: "semantic",
        pending: 9,
        in_flight: 1,
        activity: { stage: "ocr", page: 2, total_pages: 40 },
      }),
    ];
    const paused = sampleGovernor({ mode: "paused" });
    const progress: IndexProgress = {
      phase: "scanning",
      current: 1,
      total: 4,
      file: "",
      message: "",
    };
    const walking = { walking: { scanned: 30 } } as const;

    const order = [
      statusBarView(
        barInput({
          status: sampleIndexStatus({
            governor: paused,
            lanes: busyLanes,
            reconcile: walking,
          }),
          progress,
          health: { ...CLEAN, issues: [sampleHealthIssue()] },
        }),
      ).state,
      statusBarView(
        barInput({
          status: sampleIndexStatus({
            governor: paused,
            lanes: busyLanes,
            reconcile: walking,
          }),
          health: { ...CLEAN, issues: [sampleHealthIssue()] },
        }),
      ).state,
      statusBarView(
        barInput({
          status: sampleIndexStatus({ lanes: busyLanes, reconcile: walking }),
        }),
      ).state,
      statusBarView(
        barInput({ status: sampleIndexStatus({ lanes: busyLanes }) }),
      ).state,
      statusBarView(
        barInput({
          status: sampleIndexStatus({
            lanes: [
              lane({ lane: "fast" }),
              lane({
                lane: "semantic",
                pending: 9,
                in_flight: 1,
                activity: { stage: "ocr", page: 2, total_pages: 40 },
              }),
            ],
          }),
        }),
      ).state,
      statusBarView(
        barInput({
          status: sampleIndexStatus({
            lanes: [lane({ lane: "semantic", pending: 9, in_flight: 1 })],
          }),
          health: { ...CLEAN, issues: [sampleHealthIssue()] },
        }),
      ).state,
      statusBarView(
        barInput({
          status: sampleIndexStatus({ lanes: idleLanes() }),
          health: { ...CLEAN, errors: 1 },
        }),
      ).state,
      statusBarView(
        barInput({ status: sampleIndexStatus({ lanes: idleLanes() }) }),
      ).state,
    ];

    assert.deepEqual(order, [
      "reindex",
      "paused",
      "scanning",
      "fast",
      "ocr",
      "embedding",
      "issue",
      "ready",
    ]);
  });

  test("status_bar_never_shows_a_path_or_unreported_count", () => {
    // Whatever the engine sends, the bar renders copy, never a path, a file
    // name, a NaN, or a count no lane reported.
    const inputs: StatusBarInput[] = [
      barInput(),
      barInput({
        status: null,
        health: null,
        roots: null,
        documents: undefined,
      }),
      barInput({
        progress: {
          phase: "scanning",
          current: 5,
          total: 0,
          file: "C:\\Users\\example\\private\\taxes-2025.pdf",
          message: "C:\\Users\\example\\private",
        },
        roots: [sampleRoot({ path: "D:\\Elsewhere" })],
      }),
      barInput({
        status: sampleIndexStatus({
          lanes: [
            lane({ lane: "semantic", pending: 2, in_flight: 1 }),
            lane({ lane: "fast", pending: -4 }),
          ],
          reconcile: "idle",
        }),
        coverage: [
          sampleCoverage({ passages_total: 10, passages_embedded: 40 }),
        ],
      }),
      barInput({
        status: sampleIndexStatus({
          lanes: [
            lane({
              lane: "semantic",
              pending: 1,
              in_flight: 1,
              activity: { stage: "ocr", page: 1, total_pages: Number.NaN },
            }),
          ],
        }),
      }),
    ];

    for (const input of inputs) {
      for (const locale of ["en", "pt"] as const) {
        const text = barText(statusBarView(input), locale);
        assert.doesNotMatch(text, /[\\/]|Users|example|private|taxes|\.pdf/);
        assert.doesNotMatch(text, /NaN|undefined|Infinity/);
        assert.ok(text.length > 0);
      }
    }

    // A malformed embedded count cannot inflate the percentage past 100 %.
    const inflated = statusBarView(inputs[3]);
    assert.equal(inflated.percent, 1);
    assert.equal(barText(inflated), "Semantic indexing · 100% (2 files left)");
  });

  test("status_bar_counts_in_flight_file_instead_of_zero_remaining", () => {
    const fast = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [lane({ lane: "fast", pending: 0, in_flight: 1 })],
        }),
      }),
    );
    assert.equal(fast.state, "fast");
    assert.equal(fast.values.count, 1);
    assert.doesNotMatch(barText(fast), /\b0\b/);

    const ocr = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [
            lane({
              lane: "semantic",
              pending: 0,
              in_flight: 1,
              activity: { stage: "ocr", page: 2, total_pages: 5 },
            }),
          ],
        }),
      }),
    );
    assert.equal(ocr.state, "ocr");
    assert.equal(ocr.values.count, 1);

    const embedding = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [lane({ lane: "semantic", pending: 0, in_flight: 1 })],
        }),
        coverage: [],
      }),
    );
    assert.equal(embedding.state, "embedding");
    assert.equal(embedding.values.count, 1);
    assert.equal(barText(embedding), "Semantic indexing · 1 file left");

    // Out-of-bounds OCR page (0 or > total_pages) must fall through to embedding.
    const badOcr = statusBarView(
      barInput({
        status: sampleIndexStatus({
          lanes: [
            lane({
              lane: "semantic",
              pending: 1,
              in_flight: 1,
              activity: { stage: "ocr", page: 0, total_pages: 5 },
            }),
          ],
        }),
      }),
    );
    assert.equal(badOcr.state, "embedding");
  });
});

// SPEC-0014-R36 v0.30, ADR-0092: live updates and indexing are told apart.
// SPEC-0014-R127: with a long queue the bar names what happens now, not the
// embedding that cannot run.
test("verifying_pause_is_named", () => {
  const status = sampleIndexStatus({
    lanes: idleLanes().map((entry) => ({
      ...entry,
      pending: 65_000,
      paused: "verifying" as const,
    })),
  });
  const bar = statusBarView(barInput({ status }));
  assert.equal(bar.state, "verifying");
  assert.equal(barText(bar), "Checking the index · search works meanwhile");
  assert.equal(
    barText(bar, "pt"),
    "Verificando o índice · a busca funciona enquanto isso",
  );

  const semantic = governorView(status).lanes.find(
    (view) => view.lane === "semantic",
  );
  assert.equal(semantic?.pausedKey, "folders.pause.verifying");

  // The user's own pause still wins.
  const paused = sampleGovernor({ mode: "paused" });
  assert.equal(
    statusBarView(barInput({ status: { ...status, governor: paused } })).state,
    "paused",
  );
});

// SPEC-0014-R127: a damaged index says so, over every queued job and every
// other indexing issue.
test("database_damage_has_its_own_copy", () => {
  const health: IndexHealth = {
    ...CLEAN,
    issues: [
      sampleHealthIssue({ kind: "index_failed" }),
      sampleHealthIssue({ kind: "database_damaged" }),
    ],
  };
  const issue = indexIssueView(health);
  assert.equal(issue?.kind, "database_damaged");
  assert.ok(issue);
  assert.match(
    i18n("en").t(issue.bodyKey),
    /damaged.*indexing has stopped.*files are not affected.*Close Seeky and open it again\. If the index cannot be opened then, Seeky offers to rebuild it\.$/,
  );
  assert.match(
    i18n("pt").t(issue.bodyKey),
    /danificado.*indexação parou.*arquivos não foram afetados.*Feche o Seeky e abra-o de novo\. Se o índice não abrir, o Seeky oferece a reconstrução\.$/,
  );

  const status = sampleIndexStatus({
    lanes: idleLanes({ pending: 65_000, paused: "writes_paused" }),
  });
  const bar = statusBarView(barInput({ status, health }));
  assert.equal(bar.state, "issue");
  assert.equal(bar.dot, "issue");
});

// SPEC-0014-R128
test("an_unreadable_ignore_list_has_its_own_copy", () => {
  const health: IndexHealth = {
    ...CLEAN,
    issues: [
      sampleHealthIssue({ kind: "index_completed_with_errors" }),
      sampleHealthIssue({ kind: "exclusions_unreadable" }),
    ],
  };
  const issue = indexIssueView(health);
  assert.equal(issue?.kind, "exclusions_unreadable");
  assert.ok(issue);
  assert.match(i18n("en").t(issue.bodyKey), /Start a new list/);
  assert.match(i18n("pt").t(issue.bodyKey), /Comece uma nova lista/);
  assert.equal(statusBarView(barInput({ health })).state, "issue");
});

test("status_bar_distinguishes_watcher_and_index_issues", () => {
  const watcher = (
    kind: "partial" | "unavailable" | "resource_limit" | "internal",
  ) =>
    sampleHealthIssue({
      domain: "watcher",
      kind,
      root_id: "root-1",
      root_path: "C:\\corpus\\Alpha",
    });
  const limited = statusBarView(
    barInput({ health: { ...CLEAN, issues: [watcher("resource_limit")] } }),
  );
  assert.equal(limited.state, "degraded");
  assert.equal(limited.dot, "neutral");
  assert.equal(barText(limited), "Live updates limited");
  assert.equal(barText(limited, "pt"), "Atualizações ao vivo limitadas");
  assert.equal(
    barText(
      statusBarView(
        barInput({ health: { ...CLEAN, issues: [watcher("partial")] } }),
      ),
    ),
    "Live updates limited",
  );
  const off = statusBarView(
    barInput({ health: { ...CLEAN, issues: [watcher("unavailable")] } }),
  );
  assert.equal(barText(off), "Live updates off");
  assert.equal(
    barText(
      statusBarView(
        barInput({ health: { ...CLEAN, issues: [watcher("internal")] } }),
      ),
    ),
    "Live updates off",
  );
  // An indexing issue wins and keeps its own copy.
  const index = statusBarView(
    barInput({
      health: {
        ...CLEAN,
        issues: [watcher("unavailable"), sampleHealthIssue()],
      },
    }),
  );
  assert.equal(index.state, "issue");
  assert.equal(barText(index), "Indexing needs attention");
  // An indexing kind this build does not know keeps the generic issue copy.
  const unknown = statusBarView(
    barInput({
      health: {
        ...CLEAN,
        issues: [
          sampleHealthIssue({
            kind: "future_kind" as HealthIssue["kind"],
          }),
        ],
      },
    }),
  );
  assert.equal(barText(unknown), "Indexing needs attention");
  // Recovery returns to the searchable count.
  assert.equal(statusBarView(barInput({ health: CLEAN })).state, "ready");
});
