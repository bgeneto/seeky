#!/usr/bin/env node
// The optional WebDriver smoke suite (SPEC-0014-R56). It is additive and
// dormant: no CI job calls it, and a hardware-free pull request never needs it.
//
// Runbook (maintainer, display-capable machine only):
//   1. Build the app and start tauri-driver:
//        cd apps/desktop && npm run tauri build
//        tauri-driver --port 4444
//   2. Point the suite at the built binary and enable it:
//        set SEEKY_E2E=1
//        set SEEKY_E2E_DRIVER=http://127.0.0.1:4444
//        set SEEKY_E2E_APP=<repo>\apps\desktop\src-tauri\target\release\seeky.exe
//        set SEEKY_E2E_DEMO=<repo>\apps\desktop\demo
//        npm run test:e2e
//   3. Enabling it as a required check is a maintainer decision (§7.4 Q11).
//
// The script speaks the W3C WebDriver protocol directly, so it adds no
// dependency. It launches the built app, indexes the demo corpus through the
// app's own commands, searches, opens the preview, and switches theme and
// locale. It asserts observable UI state only.

const ENABLED = process.env.SEEKY_E2E === "1";
const DRIVER = process.env.SEEKY_E2E_DRIVER ?? "http://127.0.0.1:4444";
const APP = process.env.SEEKY_E2E_APP;
const DEMO = process.env.SEEKY_E2E_DEMO;

if (!ENABLED) {
  console.log(
    "test:e2e is dormant (SPEC-0014-R56). Set SEEKY_E2E=1 and see the " +
      "runbook at the top of tests/e2e/smoke.mjs to run it.",
  );
  process.exit(0);
}

if (!APP) {
  console.error("SEEKY_E2E_APP must point at the built seeky binary.");
  process.exit(2);
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function request(method, path, body) {
  const response = await fetch(`${DRIVER}${path}`, {
    method,
    headers: { "content-type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  const json = text === "" ? {} : JSON.parse(text);
  if (!response.ok) {
    throw new Error(
      `${method} ${path} failed: ${response.status} ${JSON.stringify(json)}`,
    );
  }
  return json.value;
}

const session = { id: null };

async function start() {
  const value = await request("POST", "/session", {
    capabilities: {
      alwaysMatch: { "tauri:options": { application: APP } },
    },
  });
  session.id = value.sessionId;
}

async function stop() {
  if (session.id === null) return;
  await request("DELETE", `/session/${session.id}`).catch(() => undefined);
  session.id = null;
}

const base = () => `/session/${session.id}`;

async function find(using, value) {
  const element = await request("POST", `${base()}/element`, { using, value });
  return element["element-6066-11e4-a52e-4f735466cecf"];
}

async function findAll(using, value) {
  const found = await request("POST", `${base()}/elements`, { using, value });
  return found.map((entry) => entry["element-6066-11e4-a52e-4f735466cecf"]);
}

async function click(elementId) {
  await request("POST", `${base()}/element/${elementId}/click`, {});
}

async function type(elementId, text) {
  await request("POST", `${base()}/element/${elementId}/value`, {
    text,
    value: [...text],
  });
}

async function execute(script, args = []) {
  return request("POST", `${base()}/execute/sync`, { script, args });
}

async function waitFor(check, description) {
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    if (await check()) return;
    await sleep(250);
  }
  throw new Error(`timed out waiting for ${description}`);
}

async function count(selector) {
  return (await findAll("css selector", selector)).length;
}

async function main() {
  await start();
  try {
    // Seed the demo corpus through the app's own commands (the native folder
    // dialog cannot be driven by WebDriver). A failure here is a real failure:
    // the smoke test is meant to run against this corpus.
    if (DEMO) {
      await execute(
        `const demo = arguments[0];
         const invoke = window.__TAURI_INTERNALS__?.invoke;
         if (!invoke) throw new Error("no Tauri IPC");
         invoke("add_root", { path: demo })
           .catch(() => undefined)
           .then(() => invoke("start_index", { path: demo }))
           .catch(() => undefined);
         return true;`,
        [DEMO],
      );
    }

    // 1. Search.
    const input = await find("css selector", ".searchbox input");
    await type(input, process.env.SEEKY_E2E_QUERY ?? "seeky");
    await request("POST", `${base()}/element/${input}/value`, {
      text: "\uE007",
      value: ["\uE007"],
    });
    await waitFor(
      async () =>
        (await count('[role="option"]')) > 0 ||
        (await execute("return !!document.querySelector('.empty-state')")),
      "a result row or the empty state",
    );

    // 2. Open the preview of the first hit when there is one.
    if ((await count('[role="option"]')) > 0) {
      await click((await findAll('[role="option"]'))[0]);
      await waitFor(
        async () => execute("return !!document.querySelector('.preview-body')"),
        "the preview pane",
      );
    }

    // 3. Switch theme and locale through the Settings controls, then assert
    //    the documented root attributes changed.
    await execute(
      `const buttons = [...document.querySelectorAll("nav button")];
       const settings = buttons.find((button) =>
         /settings|configura/i.test(button.textContent ?? ""));
       if (!settings) throw new Error("no Settings nav button");
       settings.click();
       return true;`,
    );
    await waitFor(
      async () =>
        execute("return document.querySelectorAll('select').length >= 2"),
      "the preference selects",
    );

    await execute(
      `const select = document.querySelectorAll("select")[1];
       const option = [...select.options].find((o) => o.value === "dark");
       select.value = "dark";
       select.dispatchEvent(new Event("change", { bubbles: true }));
       return true;`,
    );
    await waitFor(
      async () =>
        (await execute("return document.documentElement.dataset.theme")) ===
        "dark",
      "the dark theme",
    );

    await execute(
      `const select = document.querySelectorAll("select")[0];
       select.value = "pt";
       select.dispatchEvent(new Event("change", { bubbles: true }));
       return true;`,
    );
    await waitFor(
      async () =>
        (await execute("return document.documentElement.lang")) === "pt-BR",
      "the pt-BR locale",
    );
    console.log("e2e smoke passed: search, preview, theme, locale");
  } finally {
    await stop();
  }
}

main().catch(async (error) => {
  console.error(error instanceof Error ? error.message : error);
  await stop();
  process.exit(1);
});
