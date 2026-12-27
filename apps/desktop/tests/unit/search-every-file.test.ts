// ADR-0106 on the screen: a file without text is a result that says why
// (SPEC-0014-R131), a result says which files have the same text (R132), and a
// part that was not searched is named (R134). Fake transport only.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";
import { createElement } from "react";
import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import { COMMANDS } from "../../src/api/desktop.ts";
import type {
  PreviewInfo,
  RankingEvent,
  SearchHit,
} from "../../src/api/types.ts";
import type { CatalogLocale } from "../../src/i18n/locale.ts";
import en from "../../src/i18n/locales/en.json" with { type: "json" };
import pt from "../../src/i18n/locales/pt.json" with { type: "json" };
import { PreviewPane } from "../../src/preview/PreviewPane.tsx";
import { noTextKey } from "../../src/search/noText.ts";
import { SearchView } from "../../src/search/SearchView.tsx";
import { fakeSearch } from "./desktop-fixtures.ts";
import { makeHit, makeUpdate } from "./search-fixtures.ts";
import { renderApp, resetApp, settle } from "../support/app.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

/** The closed list of SPEC-0002-R71. */
const REASONS = [
  "empty",
  "picture_too_small",
  "not_recognized",
  "no_text_found",
  "recognition_failed",
  "password",
  "too_large",
  "damaged",
  "unsupported",
  "not_read",
];

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47]);

/** A hit for a file without text, as SPEC-0002-R71 serializes it. */
function fileHit(docId: string, overrides: Partial<SearchHit> = {}): SearchHit {
  return makeHit(docId, 0, 0.5, {
    unit: "file",
    snippet: "",
    start: 0,
    end: 0,
    matched: ["filename"],
    path: `C:\\docs\\bank\\${docId}.pdf`,
    title: `${docId}.pdf`,
    ...overrides,
  });
}

function degraded(reason: string, emission = "refined"): RankingEvent {
  return { kind: "degraded", emission, stage: "retrieve", reason };
}

async function showResults(
  hits: SearchHit[],
  options: {
    locale?: CatalogLocale;
    events?: RankingEvent[];
    isFinal?: boolean;
  } = {},
) {
  const { fake, controller } = fakeSearch();
  controller.setDraft("needle");
  const view = renderLocalized(
    createElement(SearchView, {
      controller,
      onOpenPreview: () => undefined,
      roots: [],
    }),
    options.locale ?? "en",
  );
  await act(async () => {
    await controller.submit();
  });
  act(() => {
    fake.emitSearch(0, {
      ...makeUpdate({
        stage: "refined",
        hits,
        is_final: options.isFinal ?? true,
      }),
      events: options.events ?? [],
    });
  });
  return { fake, controller, view };
}

type PaneOptions = {
  locale?: CatalogLocale;
  info?: PreviewInfo | null;
  failPage?: boolean;
};

function showPreview(hit: SearchHit, options: PaneOptions = {}) {
  const calls = {
    opened: 0,
    pages: [] as number[],
    officeReads: 0,
    copiesOpened: [] as string[],
    copiesRevealed: [] as string[],
  };
  const view = renderLocalized(
    createElement(PreviewPane, {
      hit,
      snippet: null,
      document: null,
      previewInfo: options.info ?? null,
      fetchPreviewPage: async (_id: string, page: number) => {
        calls.pages.push(page);
        if (options.failPage) throw new Error("render");
        return PNG;
      },
      fetchPreviewOffice: async () => {
        calls.officeReads += 1;
        throw new Error("a file without text has no office preview");
      },
      onClose: () => undefined,
      onOpen: () => {
        calls.opened += 1;
      },
      onReveal: () => undefined,
      onOpenCopy: (docId: string) => calls.copiesOpened.push(docId),
      onRevealCopy: (docId: string) => calls.copiesRevealed.push(docId),
    }),
    options.locale ?? "en",
  );
  return { calls, view };
}

/** Submits a query in the mounted application. */
async function searchFor(query: string) {
  await settle();
  const input = screen.getByLabelText(en["search.input.label"]);
  fireEvent.change(input, { target: { value: query } });
  fireEvent.keyDown(input, { key: "Enter" });
  await settle();
}

function copiesOf(count: number, listed = count) {
  return {
    count,
    files: Array.from({ length: listed }, (_, index) => ({
      doc_id: `copy-${index}`,
      path: `\\\\?\\C:\\docs\\year-${index}\\bank\\statement.pdf`,
    })),
  };
}

describe("files without text (SPEC-0014-R131)", () => {
  afterEach(() => {
    resetApp();
    resetDom();
  });

  test("a_file_without_text_says_why", async () => {
    await showResults([
      fileHit("locked", { no_text: "password" }),
      fileHit("newer", { no_text: "from_a_newer_engine" as never }),
      fileHit("silent"),
      makeHit("letter", 4, 0.4),
    ]);
    const rows = screen.getAllByRole("option");
    const text = (index: number) =>
      rows[index].querySelector(".result-snippet")?.textContent;

    assert.equal(text(0), en["search.noText.password"]);
    assert.equal(text(1), en["search.noText.general"]);
    assert.equal(text(2), en["search.noText.general"]);
    assert.equal(text(3), "snippet of letter");
    // The row is like the others: name, folder, and type.
    assert.ok(within(rows[0]).getByText("locked.pdf"));
    assert.ok(within(rows[0]).getByText("docs\\bank"));
    assert.ok(within(rows[0]).getByText("PDF"));
    assert.ok(!rows[0].textContent?.includes("from_a_newer_engine"));
  });

  test("every_reason_has_a_sentence_in_both_languages", () => {
    for (const catalog of [en, pt] as Record<string, unknown>[]) {
      const general = catalog[noTextKey(undefined)];
      const sentences = REASONS.map((reason) => catalog[noTextKey(reason)]);
      for (const sentence of [...sentences, general]) {
        assert.equal(typeof sentence, "string");
      }
      assert.equal(new Set([...sentences, general]).size, REASONS.length + 1);
    }
    assert.equal(noTextKey("toString"), noTextKey(undefined));
    assert.equal(noTextKey(null), noTextKey(undefined));
  });

  test("the_preview_of_a_file_without_text_shows_the_file", async () => {
    for (const [ext, info] of [
      ["pdf", { kind: "pdf", pages: 3 }],
      ["png", { kind: "image", pages: 1 }],
    ] as const) {
      const { calls, view } = showPreview(
        fileHit("scan", { ext, no_text: "not_recognized" }),
        { info },
      );
      await settle();
      assert.ok(view.container.querySelector("img.preview-page-image"), ext);
      assert.deepEqual(calls.pages, [1], "from its first page");
      assert.equal(
        screen.queryByRole("group", { name: en["preview.mode.label"] }),
        null,
        "a file without text has no text mode",
      );
      view.unmount();
    }

    // A kind the application cannot show says why and offers to open it, and
    // so does a PDF that cannot be read or cannot be drawn.
    for (const [ext, info, failPage] of [
      ["docx", { kind: "document", pages: null }, false],
      ["txt", null, false],
      ["pdf", null, false],
      ["pdf", { kind: "pdf", pages: 1 }, true],
    ] as const) {
      const { calls, view } = showPreview(
        fileHit("closed", { ext, no_text: "damaged" }),
        { info, failPage },
      );
      await settle();
      assert.ok(screen.getByText(en["search.noText.damaged"]), ext);
      assert.equal(view.container.querySelector("img"), null);
      assert.equal(screen.queryByText(en["preview.page.unavailable"]), null);
      assert.equal(screen.queryByText(en["preview.source.unavailable"]), null);
      await userEvent.click(
        screen.getByRole("button", { name: en["preview.action.openFile"] }),
      );
      assert.equal(calls.opened, 1);
      assert.equal(calls.officeReads, 0, "no preview that needs its text");
      view.unmount();
    }
  });

  test("no_passage_is_requested_for_a_file_without_text", async () => {
    const { fake } = renderApp();
    await searchFor("statement");
    act(() => {
      fake.emitSearch(
        0,
        makeUpdate({
          stage: "refined",
          hits: [fileHit("scan", { no_text: "not_recognized" })],
          is_final: true,
        }),
      );
    });
    fake.failNext(COMMANDS.getDocument, new Error("unreadable"));
    await userEvent.click(screen.getByRole("option"));
    await settle();

    assert.ok(screen.getByRole("complementary"));
    assert.ok(!fake.commands().includes(COMMANDS.getPreviewContext));
    assert.ok(fake.commands().includes(COMMANDS.getDocument));
    assert.equal(screen.queryByRole("alert"), null);
  });
});

describe("copies of a result (SPEC-0014-R132)", () => {
  afterEach(() => {
    resetApp();
    resetDom();
  });

  test("a_result_says_how_many_copies_it_has", async () => {
    for (const [locale, one, three] of [
      ["en", "1 copy", "3 copies"],
      ["pt", "1 cópia", "3 cópias"],
    ] as const) {
      const { view } = await showResults(
        [
          makeHit("single", 1, 3, { copies: copiesOf(1) }),
          makeHit("triple", 2, 2, { copies: copiesOf(3) }),
          makeHit("alone", 3, 1),
          makeHit("many", 4, 0.5, { copies: copiesOf(32, 20) }),
        ],
        { locale },
      );
      const rows = screen.getAllByRole("option");
      assert.ok(within(rows[0]).getByText(one));
      assert.ok(within(rows[1]).getByText(three));
      assert.equal(rows[2].querySelector(".result-copies"), null);
      // The number of all copies, not of those that the list holds.
      assert.ok(within(rows[3]).getByText(/^32 /));
      view.unmount();
    }
  });

  test("the_copies_are_listed_with_their_folders", async () => {
    const { calls } = showPreview(
      makeHit("original", 1, 1, { copies: copiesOf(2) }),
    );
    const list = screen.getByRole("list", {
      name: en["preview.copies.title"],
    });
    const items = within(list).getAllByRole("listitem");
    assert.equal(items.length, 2);
    assert.ok(within(items[1]).getByText("statement.pdf"));
    assert.ok(within(items[1]).getByText("year-1\\bank"));

    const user = userEvent.setup();
    const open = within(items[1]).getByRole("button", {
      name: "Open statement.pdf (year-1\\bank)",
    });
    const reveal = within(items[1]).getByRole("button", {
      name: "Show in folder: statement.pdf (year-1\\bank)",
    });
    open.focus();
    await user.keyboard("{Enter}");
    await user.tab();
    assert.equal(document.activeElement, reveal);
    await user.keyboard("{Enter}");
    assert.deepEqual(calls.copiesOpened, ["copy-1"]);
    assert.deepEqual(calls.copiesRevealed, ["copy-1"]);
  });

  test("a_copy_is_opened_and_revealed_by_its_own_id", async () => {
    const { fake } = renderApp();
    await searchFor("statement");
    act(() => {
      fake.emitSearch(
        0,
        makeUpdate({
          stage: "refined",
          hits: [makeHit("original", 1, 1, { copies: copiesOf(1) })],
          is_final: true,
        }),
      );
    });
    await userEvent.click(screen.getByRole("option"));
    await settle();
    const list = screen.getByRole("list", {
      name: en["preview.copies.title"],
    });
    for (const button of within(list).getAllByRole("button")) {
      await userEvent.click(button);
    }
    await settle();

    for (const command of [COMMANDS.openDocument, COMMANDS.revealDocument]) {
      const sent = fake.invocations.filter((call) => call.command === command);
      assert.deepEqual(
        sent.map((call) => call.args),
        [{ id: "copy-0" }],
      );
    }
  });

  test("a_list_of_copies_says_when_it_is_cut", () => {
    for (const [locale, more] of [
      ["en", "and 12 more"],
      ["pt", "e mais 12"],
    ] as const) {
      const cut = showPreview(
        makeHit("original", 1, 1, { copies: copiesOf(32, 20) }),
        { locale },
      );
      assert.equal(screen.getAllByRole("listitem").length, 20);
      assert.ok(screen.getByText(more));
      cut.view.unmount();
    }
    const whole = showPreview(
      makeHit("original", 1, 1, { copies: copiesOf(20) }),
    );
    assert.equal(
      whole.view.container.querySelector(".preview-copies-more"),
      null,
    );
  });
});

describe("a part that was not searched (SPEC-0014-R134)", () => {
  afterEach(resetDom);

  const notice = (container: HTMLElement) =>
    [...container.querySelectorAll(".result-notice")].map(
      (node) => node.textContent,
    );

  test("an_index_that_did_not_answer_is_named_once", async () => {
    const events = [
      degraded("no_vectors", "hybrid"),
      degraded("no_vectors"),
      degraded("no_names"),
      degraded("no_lexical"),
    ];
    for (const [locale, expected] of [
      ["en", "Not searched: text in files, file names, meaning."],
      [
        "pt",
        "A busca não incluiu: texto dos arquivos, nomes dos arquivos e significado.",
      ],
    ] as const) {
      const { view } = await showResults([makeHit("a", 1)], {
        locale,
        events,
      });
      assert.deepEqual(notice(view.container), [expected]);
      const meta = view.container.querySelector(".result-meta");
      assert.ok(meta?.querySelector(".result-notice"), "beside the count");
      assert.equal(screen.queryByRole("alert"), null, "not an error");
      // Said once to a screen reader too, with the final count.
      assert.ok(screen.getByRole("status").textContent?.endsWith(expected));
      view.unmount();
    }

    // Only the last update says it.
    const running = await showResults([makeHit("a", 1)], {
      events,
      isFinal: false,
    });
    assert.deepEqual(notice(running.view.container), []);
    running.view.unmount();

    // A part that is switched off and another kind of fallback say nothing.
    const quiet = await showResults([makeHit("a", 1)], {
      events: [
        {
          kind: "stage",
          emission: "refined",
          stage: "retrieve",
          switch: "disabled_by_config",
        },
        degraded("reranker_budget"),
      ],
    });
    assert.deepEqual(notice(quiet.view.container), []);
  });

  test("an_exact_search_without_the_full_text_says_why_it_is_empty", async () => {
    for (const [locale, copy] of [
      ["en", en],
      ["pt", pt],
    ] as const) {
      const { view } = await showResults([], {
        locale,
        events: [degraded("no_lexical")],
      });
      assert.ok(
        screen.getByRole("heading", {
          name: copy["search.empty.textUnavailable.title"],
        }),
      );
      assert.ok(screen.getByText(copy["search.empty.textUnavailable.body"]));
      assert.equal(screen.queryByText(copy["search.empty.body"]), null);
      view.unmount();
    }

    await showResults([], { events: [degraded("no_vectors")] });
    assert.ok(screen.getByText(en["search.empty.body"]));
    assert.equal(
      screen.queryByText(en["search.empty.textUnavailable.body"]),
      null,
    );
  });
});
