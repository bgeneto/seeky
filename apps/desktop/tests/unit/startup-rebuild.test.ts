// ADR-0123: a damaged index is rebuilt on request, from the startup surface.
// The shell is the typed client over a fake transport, so each test answers the
// two commands by hand and no test waits on time.
import assert from "node:assert/strict";
import { afterEach, describe, test } from "node:test";

import { createElement } from "react";
import { act, fireEvent, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

import {
  createDesktopApi,
  type DesktopTransport,
} from "../../src/api/desktop.ts";
import { EngineGate } from "../../src/startup/EngineGate.tsx";
import { renderLocalized, resetDom } from "../support/render.tsx";

const EN = {
  loading: "Starting Seeky…",
  failed: "Seeky could not open the search index.",
  title: "The search index is damaged.",
  body: "Seeky can’t open it, but your files are not affected. Rebuild the index to use Seeky again.",
  rebuild: "Rebuild index…",
  logs: "Open logs folder",
  dialogTitle: "Rebuild the search index?",
  kept: "Seeky deletes the damaged index and your search history. Your folders then have to be indexed again. With many files this can take hours; keyword search comes back first. Your files on disk are not touched. Your settings and these folders are kept:",
  unreadable:
    "Seeky deletes the damaged index and your search history. It can’t read the list of your folders or your settings. Add your folders again afterwards, and check your settings, including what Seeky should ignore. Your files on disk are not touched.",
  more: "and 2 more",
  advice: "If this happens again, check the disk for errors.",
  confirm: "Delete and rebuild",
  cancel: "Cancel",
  progress: "Rebuilding the index…",
  inUse:
    "Another program is using the index. Close that program and try again.",
  diskFull:
    "The disk is full. Nothing was deleted. Free some space and try again.",
  rebuildFailed:
    "Seeky could not rebuild the index. The details are in the local log.",
};

const PT: typeof EN = {
  loading: "Iniciando o Seeky…",
  failed: "O Seeky não conseguiu abrir o índice de busca.",
  title: "O índice de busca está danificado.",
  body: "O Seeky não consegue abri-lo, mas seus arquivos não foram afetados. Reconstrua o índice para voltar a usar o Seeky.",
  rebuild: "Reconstruir índice…",
  logs: "Abrir pasta de registros",
  dialogTitle: "Reconstruir o índice de busca?",
  kept: "O Seeky exclui o índice danificado e o seu histórico de busca. Depois, suas pastas precisam ser indexadas de novo. Com muitos arquivos, isso pode levar horas; a busca por palavras-chave volta primeiro. Seus arquivos no disco não são alterados. Suas configurações e estas pastas são mantidas:",
  unreadable:
    "O Seeky exclui o índice danificado e o seu histórico de busca. Ele não consegue ler a lista das suas pastas nem suas configurações. Depois, adicione suas pastas de novo e confira suas configurações, inclusive o que o Seeky deve ignorar. Seus arquivos no disco não são alterados.",
  more: "e mais 2",
  advice: "Se isso acontecer de novo, verifique se o disco tem erros.",
  confirm: "Excluir e reconstruir",
  cancel: "Cancelar",
  progress: "Reconstruindo o índice…",
  inUse:
    "Outro programa está usando o índice. Feche esse programa e tente de novo.",
  diskFull:
    "O disco está cheio. Nada foi excluído. Libere espaço e tente de novo.",
  rebuildFailed:
    "O Seeky não conseguiu reconstruir o índice. Os detalhes estão no registro local.",
};

const LOCALES = [
  ["en", EN],
  ["pt", PT],
] as const;

const REBUILD = "rebuild_damaged_index";
const AWAIT = "await_engine_ready";

interface Call {
  command: string;
  args?: Record<string, unknown>;
  resolve(): void;
  reject(error: unknown): void;
}

function shell() {
  const calls: Call[] = [];
  const transport = {
    invoke(command: string, args?: Record<string, unknown>) {
      return new Promise((resolve, reject) => {
        calls.push({
          command,
          args,
          resolve: () => resolve(undefined),
          reject,
        });
      });
    },
  } as unknown as DesktopTransport;
  const last = () => calls[calls.length - 1];
  return {
    api: createDesktopApi(transport),
    calls,
    commands: () => calls.map((call) => call.command),
    last,
    /** Answers the newest call and lets the surface settle. */
    async resolve() {
      await act(async () => last().resolve());
    },
    async reject(error: unknown) {
      await act(async () => last().reject(error));
    },
  };
}

type Shell = ReturnType<typeof shell>;

function mount(host: Shell, locale: "en" | "pt" = "en") {
  renderLocalized(
    createElement(
      EngineGate,
      { api: host.api },
      createElement("div", null, "app-ready"),
    ),
    locale,
  );
}

const damaged = (folders: string[] | null) => ({
  code: "index-damaged",
  folders,
});

const button = (name: string) => screen.getByRole("button", { name });
const dialog = () => screen.getByRole("dialog");
const listed = () =>
  within(dialog())
    .queryAllByRole("listitem")
    .map((item) => item.textContent);

function openDialog(text = EN) {
  fireEvent.click(button(text.rebuild));
}

function confirm(text = EN) {
  fireEvent.click(button(text.confirm));
}

describe("rebuild of a damaged index", () => {
  afterEach(resetDom);

  // SPEC-0014-R150
  test("a_damaged_index_offers_the_rebuild_in_en_and_pt", async () => {
    for (const [locale, text] of LOCALES) {
      const host = shell();
      mount(host, locale);
      assert.ok(screen.getByText(text.loading));

      await host.reject(damaged(["C:\\docs"]));
      assert.ok(screen.getByText(text.title));
      assert.ok(screen.getByText(text.body));
      assert.ok(button(text.logs));
      assert.equal(screen.queryByText(text.failed), null);
      assert.equal(screen.queryByText("app-ready"), null);
      assert.equal(screen.queryByRole("dialog"), null);

      openDialog(text);
      assert.ok(screen.getByRole("dialog", { name: text.dialogTitle }));
      assert.ok(button(text.confirm));
      assert.ok(within(dialog()).getByText(text.advice));
      assert.equal(document.activeElement, button(text.cancel));
      resetDom();
    }
  });

  // SPEC-0014-R150
  test("other_failures_do_not_offer_it", async () => {
    const others: unknown[] = [
      { code: "failed" },
      { code: "index-newer", folders: null },
      { code: "index-damaged" },
      { code: "index-damaged", folders: "C:\\docs" },
      { code: "index-damaged", folders: [1] },
      "index-damaged",
      new Error("open failed"),
      null,
      undefined,
    ];
    for (const [locale, text] of LOCALES) {
      for (const error of others) {
        const host = shell();
        mount(host, locale);
        await host.reject(error);
        assert.ok(screen.getByText(text.failed), String(error));
        assert.ok(button(text.logs));
        assert.equal(screen.queryByText(text.title), null);
        assert.equal(
          screen.queryByRole("button", { name: text.rebuild }),
          null,
        );
        assert.deepEqual(host.commands(), [AWAIT]);
        resetDom();
      }
    }
  });

  // SPEC-0014-R150
  test("the_confirmation_names_the_folders_and_what_is_lost", async () => {
    const folders = Array.from({ length: 12 }, (_, i) => `D:\\f${i + 1}`);
    // The engine stores the verbatim form; a person does not read it.
    folders[0] = "\\\\?\\D:\\f1";
    const firstTen = Array.from({ length: 10 }, (_, i) => `D:\\f${i + 1}`);
    for (const [locale, text] of LOCALES) {
      const host = shell();
      mount(host, locale);
      await host.reject(damaged(folders));
      openDialog(text);
      assert.ok(within(dialog()).getByText(text.kept));
      assert.deepEqual(listed(), [...firstTen, text.more]);
      assert.equal(within(dialog()).queryByText(text.unreadable), null);
      resetDom();
    }

    const host = shell();
    mount(host);
    await host.reject(damaged(firstTen));
    openDialog();
    assert.deepEqual(listed(), firstTen, "ten folders need no count line");

    resetDom();
    const empty = shell();
    mount(empty);
    await empty.reject(damaged([]));
    openDialog();
    assert.deepEqual(listed(), ["No folders"]);
  });

  // SPEC-0014-R150
  test("the_confirmation_says_when_the_folders_cannot_be_read", async () => {
    for (const [locale, text] of LOCALES) {
      const host = shell();
      mount(host, locale);
      await host.reject(damaged(null));
      openDialog(text);
      assert.ok(within(dialog()).getByText(text.unreadable));
      assert.ok(within(dialog()).getByText(text.advice));
      assert.equal(within(dialog()).queryByText(text.kept), null);
      assert.deepEqual(listed(), []);
      resetDom();
    }
  });

  // SPEC-0014-R150
  test("only_the_second_form_agrees_to_start_without_folders", async () => {
    const cases: [string[] | null, boolean][] = [
      [["C:\\docs"], false],
      // A readable list without folders is still a list that was read.
      [[], false],
      [null, true],
    ];
    for (const [folders, withoutFolders] of cases) {
      const host = shell();
      mount(host);
      await host.reject(damaged(folders));
      openDialog();
      confirm();
      assert.equal(host.last().command, REBUILD);
      assert.deepEqual(host.last().args, { withoutFolders });
      resetDom();
    }
  });

  // SPEC-0014-R150
  test("cancel_changes_nothing", async () => {
    const host = shell();
    mount(host);
    await host.reject(damaged(["C:\\docs"]));

    const leave = [
      () => fireEvent.click(button(EN.cancel)),
      () => fireEvent.keyDown(button(EN.cancel), { key: "Escape" }),
    ];
    for (const cancel of leave) {
      openDialog();
      cancel();
      assert.equal(screen.queryByRole("dialog"), null);
      assert.ok(screen.getByText(EN.title));
      assert.equal(document.activeElement, button(EN.rebuild));
    }
    assert.deepEqual(host.commands(), [AWAIT]);
  });

  // SPEC-0014-R150
  test("a_refused_rebuild_shows_its_reason", async () => {
    for (const [locale, text] of LOCALES) {
      const reasons: [string, string][] = [
        ["index-in-use", text.inUse],
        ["disk-full", text.diskFull],
        ["rebuild-failed", text.rebuildFailed],
        // A code that this screen does not know is still a rebuild that failed.
        ["something-new", text.rebuildFailed],
      ];
      for (const [code, sentence] of reasons) {
        const host = shell();
        mount(host, locale);
        await host.reject(damaged(["C:\\before"]));
        openDialog(text);
        confirm(text);
        assert.ok(screen.getByText(text.progress));
        assert.equal(screen.queryByRole("dialog"), null);
        assert.equal(
          screen.queryByRole("button", { name: text.rebuild }),
          null,
        );

        await host.reject(code);
        assert.deepEqual(host.commands(), [AWAIT, REBUILD, AWAIT], code);
        await host.reject(damaged(["C:\\after"]));
        assert.ok(screen.getByText(sentence), code);
        assert.ok(screen.getByText(text.title));
        assert.equal(screen.queryByRole("dialog"), null);
        openDialog(text);
        assert.deepEqual(listed(), ["C:\\after"], "folders as read now");

        confirm(text);
        assert.equal(screen.queryByText(sentence), null, "a new attempt");
        resetDom();
      }
    }

    // The dialog opens again, and it is the second form even if the gate
    // still names folders.
    for (const again of [null, ["C:\\docs"]]) {
      const host = shell();
      mount(host);
      await host.reject(damaged(["C:\\docs"]));
      openDialog();
      confirm();
      await host.reject("folders-unreadable");
      await host.reject(damaged(again));
      assert.ok(within(dialog()).getByText(EN.unreadable));
      assert.equal(document.activeElement, button(EN.cancel));
      assert.equal(screen.queryByText(EN.rebuildFailed), null);
      confirm();
      assert.deepEqual(host.last().args, { withoutFolders: true });
      resetDom();
    }

    // Only a second call gets this code, and the surface does not show it.
    const host = shell();
    mount(host);
    await host.reject(damaged(["C:\\docs"]));
    openDialog();
    confirm();
    await host.reject("rebuild-refused");
    await host.reject(damaged(["C:\\docs"]));
    assert.ok(screen.getByText(EN.title));
    for (const sentence of [EN.inUse, EN.diskFull, EN.rebuildFailed]) {
      assert.equal(screen.queryByText(sentence), null);
    }
    assert.equal(screen.queryByRole("dialog"), null);
  });

  // SPEC-0014-R150
  test("the_app_mounts_after_the_rebuild", async () => {
    const host = shell();
    mount(host);
    await host.reject(damaged(["C:\\docs"]));

    const user = userEvent.setup();
    await user.tab();
    assert.equal(document.activeElement, button(EN.rebuild));
    await user.keyboard("{Enter}");
    assert.equal(document.activeElement, button(EN.cancel));
    await user.tab();
    await user.keyboard("{Enter}");
    assert.equal(host.last().command, REBUILD);
    assert.ok(screen.getByText(EN.progress));

    await host.resolve();
    assert.deepEqual(host.commands(), [AWAIT, REBUILD, AWAIT]);
    assert.equal(screen.queryByText("app-ready"), null, "the gate decides");

    await host.resolve();
    assert.ok(screen.getByText("app-ready"));
    assert.equal(screen.queryByText(EN.progress), null);

    // The last open of the command can still fail, for a reason of its own.
    resetDom();
    const failing = shell();
    mount(failing);
    await failing.reject(damaged(["C:\\docs"]));
    openDialog();
    confirm();
    await failing.resolve();
    await failing.reject({ code: "failed" });
    assert.ok(screen.getByText(EN.failed));
    assert.equal(screen.queryByRole("button", { name: EN.rebuild }), null);
    assert.equal(screen.queryByText("app-ready"), null);
  });
});
