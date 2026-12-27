import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import "./App.css";
import type { DesktopApi } from "./api/desktop.ts";
import type {
  HitSnippet,
  PreviewInfo,
  TextContextWindow,
} from "./api/types.ts";
import {
  backendNotice,
  noticeText,
  uiLogEntry,
  type Notice,
} from "./app/viewModel.ts";
import { Icon } from "./components/Icon.tsx";
import { SearchPlaceholder } from "./components/SearchPlaceholder.tsx";
import { Switch } from "./components/Switch.tsx";
import { Toast } from "./components/Toast.tsx";
import { useI18n } from "./i18n/I18nProvider";
import type { MessageKey, MessageValues } from "./i18n/messages";
import { OPERATION_ERROR_KEYS } from "./i18n/operations";
import { createIndexingController } from "./indexing/controller.ts";
import { foldersView } from "./indexing/folders.ts";
import { createExclusionsController } from "./exclusions/controller.ts";
import { FoldersView } from "./indexing/FoldersView.tsx";
import {
  cpuNoticeKey,
  statusBarView,
  type StatusBarDot,
} from "./indexing/status.ts";
import { useIndexingState } from "./indexing/useIndexing.ts";
import {
  PREVIEW_DEFAULT,
  PREVIEW_MIN,
  PREVIEW_WIDTH_KEY,
  clampPreviewWidth,
  keyboardResize,
  maxPreviewWidth,
  parsePreviewWidth,
} from "./layout/previewWidth";
import { Onboarding } from "./onboarding/Onboarding.tsx";
import {
  ONBOARDING_KEY,
  calibrateOffered,
  downloadView,
  onboardingDue,
  webgpuMeasured,
  type OnboardingStep,
} from "./onboarding/onboarding.ts";
import { previewMode } from "./preview/adapters.ts";
import { PreviewPane } from "./preview/PreviewPane.tsx";
import { isFileOnly } from "./search/noText.ts";
import { browserStorage, createPreferenceStore } from "./preferences";
import type { ResultRow } from "./search/emissions.ts";
import { createSearchController } from "./search/controller.ts";
import {
  copyTextForAction,
  isNativeContextMenuTarget,
  type ResultMenuAction,
} from "./search/contextMenu.ts";
import { createFileIconStore } from "./search/fileIcons.ts";
import type { LiveInputKind } from "./search/liveSubmit.ts";
import { SearchView } from "./search/SearchView.tsx";
import { parseSearchLimit, SEARCH_LIMIT_KEY } from "./search/resultLimit.ts";
import {
  contextDue,
  followPreview,
  isSearching,
  searchOfResult,
  type SearchRun,
} from "./search/store.ts";
import { useSearchState } from "./search/useSearchState.ts";
import { createSettingsController } from "./settings/controller.ts";
import {
  SettingsView,
  type SettingsDestination,
} from "./settings/SettingsView.tsx";
import { useTheme } from "./theme/ThemeProvider";
import type { DocumentView, SearchHit } from "./types";

type View = "search" | "files" | "settings";

/** The row the preview shows, kept by its key across emissions (R50, R136). */
type PreviewTarget = {
  key: string;
  hit: SearchHit;
  snippet: HitSnippet | null;
};

const layoutStore = createPreferenceStore(browserStorage);

/** The status bar's dot per state; `neutral` is the plain, unlit dot. */
const DOT_CLASS: Record<StatusBarDot, string> = {
  busy: "dot busy",
  neutral: "dot",
  issue: "dot issue",
  ready: "dot ready",
};

function App({ api }: { api: DesktopApi }) {
  const { i18n, preference, setPreference } = useI18n();
  const theme = useTheme();
  const { t } = i18n;
  const [view, setView] = useState<View>("search");
  const [settingsEntry, setSettingsEntry] = useState<{
    destination: SettingsDestination;
    revision: number;
  }>({ destination: "general", revision: 0 });
  const openSettings = useCallback(
    (destination: SettingsDestination = "general") => {
      setSettingsEntry((entry) => ({
        destination,
        revision: entry.revision + 1,
      }));
      setView("settings");
    },
    [],
  );

  const [focusSearchTick, setFocusSearchTick] = useState(0);
  const [queryFocused, setQueryFocused] = useState(false);
  const queryRef = useRef<HTMLInputElement>(null);
  const composingRef = useRef(false);
  const pendingInputKind = useRef<LiveInputKind | null>(null);
  const helpRef = useRef<HTMLButtonElement>(null);
  const openedHelp = useRef(false);
  // Raw IPC errors are diagnostic data; the UI shows an operation message (R8).
  const [error, setError] = useState<MessageKey | null>(null);
  const [toast, setToast] = useState<{ id: number; notice: Notice } | null>(
    null,
  );
  const toastSequence = useRef(0);
  // SPEC-0017-R14: a shown error or notice key also goes to the local log.
  const logShown = useCallback(
    (shown: Notice | MessageKey) => {
      const entry = uiLogEntry(shown);
      if (entry !== null) {
        void api.logUiEvent(entry.level, entry.key).catch(() => undefined);
      }
    },
    [api],
  );
  const showToast = useCallback(
    (notice: Notice) => {
      setToast({ id: ++toastSequence.current, notice });
      logShown(notice);
    },
    [logShown],
  );
  useEffect(() => {
    if (error !== null) logShown(error);
  }, [error, logShown]);
  const dismissToast = useCallback((id: number) => {
    setToast((current) => (current?.id === id ? null : current));
  }, []);
  const [selected, setSelected] = useState<DocumentView | null>(null);
  const [previewContext, setPreviewContext] =
    useState<TextContextWindow | null>(null);
  const [previewInfo, setPreviewInfo] = useState<
    PreviewInfo | null | undefined
  >(undefined);
  // The preview target: a row key plus the hit and snippet of its last
  // emission (R49, R50). It follows the key, so a reorder never shows the wrong
  // snippet and a later emission's snippet replaces an earlier one.
  const [preview, setPreview] = useState<PreviewTarget | null>(null);
  // Ignores a `get_document` reply for a hit the user has already replaced.
  const previewRequest = useRef(0);
  // The same for the context, which also changes with the passage (R136).
  const contextRequest = useRef(0);
  const askedChunk = useRef<number | null>(null);
  const previewRef = useRef<HTMLElement>(null);
  const [probing, setProbing] = useState<string | null>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [previewWidth, setPreviewWidth] = useState(() =>
    parsePreviewWidth(layoutStore.read(PREVIEW_WIDTH_KEY)),
  );
  // The welcome tour opens by itself until it is finished or closed once;
  // the search tips reopen it on its search step.
  const [tour, setTour] = useState<OnboardingStep | null>(null);
  const tourOffered = useRef(false);

  // The Settings surface's diagnostics/offer controller (R42-R44); it lives
  // for the app session so the one GPU offer is dismissed once (R44).
  const settingsController = useMemo(
    () => createSettingsController(api),
    [api],
  );
  const settings = useSyncExternalStore(
    settingsController.subscribe,
    settingsController.getState,
  );
  const [rerankBusy, setRerankBusy] = useState(false);

  // R113: keep the limit available to the existing controller on each request.
  const searchLimitStore = useMemo(
    () => createPreferenceStore(browserStorage),
    [],
  );
  const [searchLimit, setSearchLimit] = useState(() =>
    parseSearchLimit(searchLimitStore.read(SEARCH_LIMIT_KEY)),
  );
  const searchLimitRef = useRef(searchLimit);

  function changeSearchLimit(limit: number) {
    searchLimitRef.current = limit;
    setSearchLimit(limit);
    searchLimitStore.write(SEARCH_LIMIT_KEY, String(limit));
  }

  // The search view runs over the injected typed client (SPEC-0014-R18-R30).
  const searchController = useMemo(
    () =>
      createSearchController(api, {
        get limit() {
          return searchLimitRef.current;
        },
        isRerankEnabled: () =>
          settingsController.getState().rerankingEnabled === true,
      }),
    [api, settingsController],
  );
  // SPEC-0014-R90: one in-memory icon store per app run.
  const fileIcons = useMemo(
    () => createFileIconStore((extension) => api.getFileTypeIcon(extension)),
    [api],
  );
  const search = useSearchState(searchController);
  const query = search.draft;
  const searching = isSearching(search);

  // The Folders screen runs over the typed indexing client (R31-R36).
  const indexingController = useMemo(
    () => createIndexingController(api, { visibility: document }),
    [api],
  );
  const exclusionsController = useMemo(
    () =>
      createExclusionsController(api, () => void indexingController.refresh()),
    [api, indexingController],
  );
  const indexing = useIndexingState(indexingController);
  useEffect(() => {
    if (indexing.notice !== null) showToast(indexing.notice);
  }, [indexing.notice, showToast]);
  const status = indexing.status;
  const health = status?.health;
  const folders = useMemo(
    () =>
      foldersView({
        roots: indexing.roots,
        rootsLoaded: indexing.rootsLoaded,
        coverage: indexing.index?.coverage ?? [],
        index: indexing.index?.status ?? null,
        governor: indexing.governor,
        health: health ?? null,
        capabilities: indexing.capabilities,
        provisioning: indexing.provisioning,
        firstRun: indexing.firstRun,
        repairing: indexing.repairing,
        repairOutcome: indexing.repairOutcome,
        pendingScope: indexing.pendingScope,
        removingRootIds: indexing.removingRootIds,
        progress: indexing.progress,
      }),
    [indexing],
  );

  const download = downloadView({
    plan: indexing.firstRun.plan,
    busy: indexing.firstRun.busy,
    errorKey: indexing.firstRun.errorKey,
    provisioning: indexing.provisioning,
  });

  // ADR-0073: the tour calibrates the hardware only on a host the engine
  // offers WebGPU for, with the pack installed, and with nothing measured yet.
  // The measurement is the engine's own answer for this runtime tuple and this
  // device; a shell that predates the field falls back to the observed events,
  // which is what the tour used before the engine could say it (SPEC-0014-R105).
  const measured =
    settings.diagnostics?.measured_for_current_fingerprint ??
    webgpuMeasured(settings.diagnostics, settings.benchmarkReport);
  const calibrate = calibrateOffered({
    availableBackends: status?.available_backends,
    webgpuInstalled: (settings.packs ?? []).some(
      (pack) => pack.kind === "webgpu" && pack.installed,
    ),
    measured,
  });

  // First run: once the plan shows the search model is missing, the tour
  // opens by itself, once, until it is finished or closed. An installation
  // that already has everything never sees it unasked.
  const firstRunPlan = indexing.firstRun.plan;
  useEffect(() => {
    if (tourOffered.current || firstRunPlan === null) return;
    tourOffered.current = true;
    if (
      !firstRunPlan.complete &&
      onboardingDue(layoutStore.read(ONBOARDING_KEY))
    ) {
      setTour("welcome");
    }
  }, [firstRunPlan]);

  function closeTour() {
    layoutStore.write(ONBOARDING_KEY, "done");
    setTour(null);
    if (openedHelp.current) {
      openedHelp.current = false;
      helpRef.current?.focus();
    } else {
      queryRef.current?.focus();
    }
  }

  function contentWidth() {
    return contentRef.current?.getBoundingClientRect().width ?? 0;
  }

  function commitPreviewWidth(width: number) {
    setPreviewWidth(width);
    layoutStore.write(PREVIEW_WIDTH_KEY, String(width));
  }

  // SPEC-0014-R17: drag the separator; the width persists on release.
  function startPreviewResize(event: ReactPointerEvent<HTMLDivElement>) {
    const rect = contentRef.current?.getBoundingClientRect();
    if (event.button !== 0 || !rect) return;
    event.preventDefault();
    const handle = event.currentTarget;
    handle.setPointerCapture(event.pointerId);
    document.body.classList.add("resizing");
    let latest = clampPreviewWidth(previewWidth, rect.width);
    const move = (moveEvent: PointerEvent) => {
      latest = clampPreviewWidth(rect.right - moveEvent.clientX, rect.width);
      setPreviewWidth(latest);
    };
    const end = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
      document.body.classList.remove("resizing");
      commitPreviewWidth(latest);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
  }

  function onPreviewResizeKey(event: ReactKeyboardEvent<HTMLDivElement>) {
    const width = contentWidth();
    const next = keyboardResize(
      clampPreviewWidth(previewWidth, width),
      event.key,
      width,
    );
    if (next === null) return;
    event.preventDefault();
    commitPreviewWidth(next);
  }

  useEffect(() => {
    void indexingController.start();
    return () => {
      indexingController.stop();
    };
  }, [indexingController]);

  useEffect(() => {
    if (api.onTrayOpenSettings === undefined) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    void api
      .onTrayOpenSettings(() => {
        if (active) openSettings();
      })
      .then((off) => {
        if (active) {
          unlisten = off;
        } else {
          off();
        }
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [api, openSettings]);

  // SPEC-0014-R108 / ADR-0076: pressing the global shortcut always switches to
  // Search and focuses the query input.
  useEffect(() => {
    if (api.onShortcutFocusSearch === undefined) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    void api
      .onShortcutFocusSearch(() => {
        if (!active) return;
        setView("search");
        setFocusSearchTick((n) => n + 1);
      })
      .then((off) => {
        if (active) {
          unlisten = off;
        } else {
          off();
        }
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [api]);

  useEffect(() => {
    if (focusSearchTick === 0 || view !== "search") return;
    const input =
      queryRef.current ??
      (document.getElementById("search-query") as HTMLInputElement | null);
    input?.focus();
    input?.select();
  }, [focusSearchTick, view]);

  // R59/§5.12: a SearchBusy notice sends focus back to the query input.
  useEffect(() => {
    if (search.busy) document.getElementById("search-query")?.focus();
  }, [search.busy]);

  useEffect(() => {
    function focusSearch(event: KeyboardEvent) {
      if (
        !(event.ctrlKey || event.metaKey) ||
        event.altKey ||
        event.shiftKey ||
        event.key.toLowerCase() !== "k" ||
        document.querySelector('[role="dialog"][aria-modal="true"]')
      ) {
        return;
      }
      event.preventDefault();
      setView("search");
      queryRef.current?.focus();
    }
    document.addEventListener("keydown", focusSearch);
    return () => document.removeEventListener("keydown", focusSearch);
  }, []);

  useEffect(() => {
    if (view !== "search") {
      setQueryFocused(false);
      setSelected(null);
      setPreview(null);
      previewRequest.current += 1;
      // Leaving the view cancels the session and drops the slot (§5.6).
      searchController.leave();
    }
  }, [view, searchController]);

  // R50, R136: the preview follows its row across emissions, so it picks up
  // the snippet of a later emission (and never that of the row which now has
  // its old position). It also goes with a list that is removed (F4), and any
  // reply still in flight is then discarded instead of reopening a stale pane.
  useEffect(() => {
    if (preview === null) return;
    const next = followPreview(search, preview.key);
    if (next.kind === "waits") return;
    if (next.kind === "ends") {
      const held = previewRef.current?.contains(document.activeElement);
      dropPreview();
      if (held) {
        const list = document.getElementById("search-results");
        (list ?? queryRef.current)?.focus();
      }
      return;
    }
    const { key, hit, snippet } = next.row;
    // Another file: the row that holds this one as a copy.
    if (hit.doc_id !== preview.hit.doc_id) {
      void openPreview(next.row);
      return;
    }
    if (hit.chunk_id !== preview.hit.chunk_id) dropContext();
    if (contextDue(askedChunk.current, next.row, isSearching(search))) {
      askContext(next.row);
    }
    if (hit !== preview.hit || snippet !== preview.snippet) {
      setPreview({ key, hit, snippet });
    }
  }, [search, preview]);

  // R147: an action in the preview records the search that made its result,
  // also while a newer list lacks the document.
  const previewSearch = useRef<SearchRun | null>(null);
  useEffect(() => {
    previewSearch.current =
      preview === null
        ? null
        : searchOfResult(search, preview.key, previewSearch.current);
  }, [search, preview]);
  const recordPreviewAction = () =>
    searchController.recordAction(previewSearch.current);

  /** An action of the preview on the file of its row, or on a copy of it. */
  function actOnPreview(
    action: (file: { doc_id: string }) => Promise<void>,
    file: { doc_id: string },
  ) {
    recordPreviewAction();
    void action(file);
  }

  // §5.6 rule 6: a teardown cancels the active session, drops the capability
  // subscription, and ignores later calls. The cleanup must be replayable:
  // React StrictMode's development effect replay runs setup, cleanup, setup
  // without remounting, so it stops the controller instead of disposing it,
  // and the setup re-arms it (F1 of the 2026-12-01 manual validation).
  useEffect(() => {
    searchController.start();
    return () => searchController.stop();
  }, [searchController]);
  // The same replay rule for the Settings controller: `stop()` is reversible,
  // so a cleanup that runs before its own setup cannot leave Settings inert
  // (it read nothing under `tauri dev` before this). Starting here also keeps
  // the main Search view's rerank toggle in sync with Settings.
  useEffect(() => {
    settingsController.start();
    return () => settingsController.stop();
  }, [settingsController]);

  // Suppress the WebView's default browser context menu on non-editable UI
  // chrome while keeping native Cut/Copy/Paste on inputs and text selections.
  useEffect(() => {
    function handleContextMenu(event: MouseEvent) {
      const selection = window.getSelection()?.toString() ?? "";
      if (!isNativeContextMenuTarget(event.target, selection)) {
        event.preventDefault();
      }
    }
    document.addEventListener("contextmenu", handleContextMenu);
    return () => document.removeEventListener("contextmenu", handleContextMenu);
  }, []);

  // SPEC-0014-R155: the folder dialog blocks the window but not the tray menu.
  const pickingFolder = useRef(false);

  async function addFolder(): Promise<boolean> {
    if (pickingFolder.current) return false;
    try {
      pickingFolder.current = true;
      const picked = await api
        .pickFolder(t("folders.dialog.addTitle"))
        .finally(() => {
          pickingFolder.current = false;
        });
      if (!picked) return false;
      await indexingController.addRoot(picked);
      setView("files");
      return true;
    } catch {
      setError(OPERATION_ERROR_KEYS.addFolder);
      return false;
    }
  }

  // The listener below lives as long as the app; the language and the tour of
  // the moment come from the last render.
  const addFolderFromTray = useRef(() => {});
  useEffect(() => {
    addFolderFromTray.current = () => {
      void addFolder().then((added) => {
        if (added && tour !== null) closeTour();
      });
    };
  });

  useEffect(() => {
    if (api.onTrayAddFolder === undefined) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    void api
      .onTrayAddFolder(() => {
        if (active) addFolderFromTray.current();
      })
      .then((off) => {
        if (active) {
          unlisten = off;
        } else {
          off();
        }
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [api]);

  function rootById(id: string) {
    return indexing.roots.find((root) => root.id === id) ?? null;
  }

  function removeRoot(id: string) {
    const root = rootById(id);
    if (root) void indexingController.removeRoot(root);
  }

  function toggleWatch(id: string) {
    const root = rootById(id);
    if (root) void indexingController.setWatching(root);
  }

  async function chooseBackend(backend: string) {
    setProbing(backend);
    setError(null);
    try {
      const info = await api.probeBackend(backend);
      // The choice is made; not knowing where each task runs is no failure.
      const [diagnostics] = await Promise.all([
        api.getProviderDiagnostics().catch(() => null),
        indexingController.refresh(),
      ]);
      showToast(backendNotice(backend, info, diagnostics?.routing));
    } catch {
      setError(OPERATION_ERROR_KEYS.probeBackend);
      await indexingController.refresh();
    } finally {
      setProbing(null);
    }
  }

  /** Forgets the context; a reply still in flight is dropped. */
  function dropContext() {
    contextRequest.current += 1;
    askedChunk.current = null;
    setPreviewContext(null);
  }

  /** Asks for the text around the passage of one row. */
  function askContext(row: ResultRow) {
    const request = ++contextRequest.current;
    askedChunk.current = row.hit.chunk_id;
    // A file without text has no passage to ask for (R131).
    if (isFileOnly(row.hit)) return;
    void api
      .getPreviewContext?.(
        row.hit.doc_id,
        row.hit.chunk_id,
        row.snippet?.start_utf8 ?? null,
        row.snippet?.end_utf8 ?? null,
      )
      .then((context) => {
        if (contextRequest.current === request) setPreviewContext(context);
      })
      .catch(() => undefined);
  }

  /**
   * Opens the preview for one row (R50). The snippet comes from the row's
   * current emission; `get_document` supplies only the surrounding text and
   * the file metadata, and is never called for a row the user did not open.
   */
  async function openPreview(row: ResultRow) {
    const request = ++previewRequest.current;
    setPreview({ key: row.key, hit: row.hit, snippet: row.snippet });
    setSelected(null);
    setPreviewInfo(undefined);
    // The effect that follows the row asks for its context.
    dropContext();

    if (previewMode(row.hit.ext) !== "text" && api.getPreviewInfo) {
      void api
        .getPreviewInfo(row.hit.doc_id)
        .then((info) => {
          if (previewRequest.current === request) {
            setPreviewInfo(info);
          }
        })
        .catch(() => {
          if (previewRequest.current === request) {
            setPreviewInfo({ kind: "text", pages: null });
          }
        });
    } else {
      setPreviewInfo(null);
    }

    try {
      const doc = await api.getDocument(row.hit.doc_id);
      if (previewRequest.current !== request) return;
      setSelected(doc);
      if (doc === null && row.snippet === null) {
        setError("errors.document.notFound");
      }
    } catch {
      if (previewRequest.current !== request) return;
      // With a snippet the preview is still complete; only the fallback body
      // needs the document, so only that case reports the failure (§5.12).
      if (row.snippet === null && !isFileOnly(row.hit)) {
        setError(OPERATION_ERROR_KEYS.loadPreview);
      }
    }
  }

  /** Takes the preview away and drops any pending reply. */
  function dropPreview() {
    previewRequest.current += 1;
    setPreview(null);
    setSelected(null);
    dropContext();
    setPreviewInfo(undefined);
  }

  /** Closes the preview and restores focus (R58). */
  function closePreview() {
    dropPreview();
    // The results list is the control that opened the preview; it is one tab
    // stop, so focusing it keeps the selected row reachable.
    document.getElementById("search-results")?.focus();
  }

  /** R52: the primary action; the shell opens an allowlisted document. */
  async function openFile(file: { doc_id: string }) {
    try {
      await api.openDocument(file.doc_id);
    } catch {
      setError(OPERATION_ERROR_KEYS.openFile);
    }
  }

  /** R52: the secondary action; the shell always reveals the document. */
  async function revealFile(file: { doc_id: string }) {
    try {
      await api.revealDocument(file.doc_id);
    } catch {
      setError(OPERATION_ERROR_KEYS.openFile);
    }
  }

  async function handleResultAction(action: ResultMenuAction, row: ResultRow) {
    switch (action) {
      case "open":
        await openFile(row.hit);
        return;
      case "reveal":
        await revealFile(row.hit);
        return;
      case "copyFile":
        try {
          await api.copyDocumentFile(row.hit.doc_id);
          showToast({ key: "search.contextMenu.copiedFile" });
        } catch {
          setError(OPERATION_ERROR_KEYS.copyFile);
        }
        return;
      case "copyPath":
      case "copyFileName":
      case "copySnippet": {
        const text = copyTextForAction(action, row.hit);
        const toastKey: MessageKey =
          action === "copyPath"
            ? "search.contextMenu.copiedPath"
            : action === "copyFileName"
              ? "search.contextMenu.copiedFileName"
              : "search.contextMenu.copiedSnippet";
        try {
          await navigator.clipboard.writeText(text);
          showToast({ key: toastKey });
        } catch {
          setError(OPERATION_ERROR_KEYS.copyText);
        }
        return;
      }
    }
  }

  const rerankPack =
    (settings.packs ?? []).find((pack) => pack.kind === "rerank") ?? null;
  const rerankAvailable = rerankPack === null || rerankPack.installed;
  const rerankEnabled = settings.rerankingEnabled === true;
  const rerankPending = settings.rerankingEnabled === null;

  async function toggleReranking() {
    if (rerankBusy || rerankPending) return;
    setRerankBusy(true);
    setError(null);
    const next = !rerankEnabled;
    try {
      await settingsController.setRerankingEnabled(next);
      const updated = settingsController.getState();
      if (updated.rerankingError !== null) {
        setError(updated.rerankingError);
        return;
      }
      searchController.invalidateLiveCache();
      const currentSearch = searchController.getState();
      if (
        currentSearch.lastQuery !== null &&
        currentSearch.draft.trim() !== ""
      ) {
        void searchController.searchAgain("auto");
      }
    } finally {
      setRerankBusy(false);
    }
  }

  const documents = status?.counts?.documents ?? 0;
  // Until the engine has listed the folders, nobody is asked to add the first.
  const hasFolders = indexing.roots.length > 0 || !indexing.rootsLoaded;
  // SPEC-0014-R101: the bar is a projection of v2 engine data; `App.tsx` only
  // formats its percentage and renders it.
  const statusBar = statusBarView({
    status: indexing.index?.status ?? null,
    coverage: indexing.index?.coverage ?? [],
    governor: indexing.governor,
    health: health ?? null,
    progress: indexing.progress,
    pendingScope: indexing.pendingScope,
    roots: indexing.roots,
    documents,
  });
  const cpuNotice = cpuNoticeKey(indexing.index?.cpu_stand_in);
  const statusBarValues: MessageValues =
    statusBar.percent === null
      ? statusBar.values
      : {
          ...statusBar.values,
          // Truncated by `displayRatio`, one decimal is all it keeps (R32).
          pct: i18n.number(statusBar.percent, {
            style: "percent",
            maximumFractionDigits: 1,
          }),
        };
  const mac = navigator.platform.startsWith("Mac");
  const bannerError = error ?? (view === "files" ? indexing.error : null);

  return (
    <div className="shell">
      <header className="app-header">
        <div className="brand">
          <img className="brand-mark" src="/seeky.png" alt="" />
          <span className="brand-name">
            seeky<span className="brand-dot">.</span>
          </span>
        </div>
        <nav className="nav" aria-label={t("nav.label")}>
          <button
            className={view === "search" ? "nav-item active" : "nav-item"}
            aria-current={view === "search" ? "page" : undefined}
            onClick={() => {
              setView("search");
              queryRef.current?.focus();
            }}
          >
            <Icon name="search" />
            {t("nav.search")}
          </button>
          <button
            className={view === "files" ? "nav-item active" : "nav-item"}
            aria-current={view === "files" ? "page" : undefined}
            onClick={() => setView("files")}
          >
            <Icon name="folder" />
            {t("nav.folders")}
          </button>
          <button
            className={view === "settings" ? "nav-item active" : "nav-item"}
            aria-current={view === "settings" ? "page" : undefined}
            onClick={() => openSettings()}
          >
            <Icon name="sliders" />
            {t("nav.settings")}
          </button>
        </nav>
      </header>

      <main className="main">
        {/* R58: every view shares one h1 and one heading order. */}
        <h1 className="sr-only">{t("window.title")}</h1>
        {view === "search" && (
          <div className="topbar" role="search">
            <div className="searchbox">
              <Icon name="search" />
              <div
                className={
                  query.length === 0 && !queryFocused
                    ? "search-field has-ghost"
                    : "search-field"
                }
              >
                <input
                  id="search-query"
                  ref={queryRef}
                  value={query}
                  onFocus={() => setQueryFocused(true)}
                  onBlur={() => setQueryFocused(false)}
                  onPaste={() => {
                    pendingInputKind.current = "paste";
                  }}
                  onDrop={() => {
                    pendingInputKind.current = "drop";
                  }}
                  onCompositionStart={() => {
                    composingRef.current = true;
                  }}
                  onCompositionEnd={(event) => {
                    composingRef.current = false;
                    searchController.inputDraft(
                      event.currentTarget.value,
                      "typing",
                    );
                  }}
                  onChange={(event) => {
                    const nextValue = event.target.value;
                    const native = event.nativeEvent as InputEvent;
                    if (composingRef.current || native.isComposing) {
                      searchController.setDraft(nextValue);
                      return;
                    }
                    const explicitKind = pendingInputKind.current;
                    pendingInputKind.current = null;
                    const inputType = native.inputType ?? "";
                    const kind: LiveInputKind =
                      explicitKind ??
                      (inputType === "insertFromPaste"
                        ? "paste"
                        : inputType === "insertFromDrop"
                          ? "drop"
                          : inputType.startsWith("delete") ||
                              nextValue.length < query.length
                            ? "delete"
                            : "typing");
                    searchController.inputDraft(nextValue, kind);
                  }}
                  onKeyDown={(event) => {
                    if (event.nativeEvent.isComposing) return;
                    if (event.key === "Enter") {
                      event.preventDefault();
                      void searchController.submit();
                    } else if (event.key === "Escape") {
                      event.preventDefault();
                      void searchController.escape();
                    } else if (event.key === "ArrowDown") {
                      const list = document.getElementById("search-results");
                      if (list) {
                        event.preventDefault();
                        list.focus();
                      }
                    }
                  }}
                  aria-label={t("search.input.label")}
                  aria-keyshortcuts="Control+K Meta+K"
                  placeholder={t("search.input.placeholder")}
                  autoComplete="off"
                  autoCorrect="off"
                  autoCapitalize="off"
                  aria-autocomplete="none"
                  spellCheck={false}
                  autoFocus
                />
                <SearchPlaceholder
                  active={query.length === 0 && !queryFocused}
                />
              </div>
              {searching && <span className="spinner" />}
              {query && !searching && (
                <button
                  type="button"
                  className="clear"
                  onClick={() => {
                    queryRef.current?.focus();
                    void searchController.clear();
                  }}
                  aria-label={t("search.input.action.clear")}
                >
                  <Icon name="x" />
                </button>
              )}
              <kbd aria-hidden="true">
                {mac ? "⌘ K" : t("search.shortcut.control")}
              </kbd>
            </div>
          </div>
        )}

        {bannerError && (
          <div className="banner error" role="alert">
            <span>{t(bannerError)}</span>
            <button
              type="button"
              onClick={() => {
                setError(null);
                indexingController.dismissError();
              }}
            >
              {t("common.action.dismiss")}
            </button>
          </div>
        )}
        <div
          ref={contentRef}
          className={
            preview && view === "search" ? "content with-preview" : "content"
          }
          style={{ "--preview-width": `${previewWidth}px` } as CSSProperties}
        >
          <section
            className={
              view === "search"
                ? "results-area search-area"
                : view === "settings"
                  ? "results-area settings-area"
                  : "results-area"
            }
          >
            {view === "search" && (
              <SearchView
                controller={searchController}
                onOpenPreview={openPreview}
                onResultAction={(action, row) =>
                  void handleResultAction(action, row)
                }
                roots={status?.roots ?? []}
                icons={fileIcons}
                toolbarEnd={
                  rerankAvailable ? (
                    <div
                      className={
                        rerankEnabled ? "rerank-toggle active" : "rerank-toggle"
                      }
                      title={t("search.rerank.hint")}
                    >
                      <span
                        id="search-rerank-label"
                        className="rerank-toggle-label"
                        onClick={() => void toggleReranking()}
                      >
                        {t("search.rerank.label")}
                      </span>
                      <Switch
                        checked={rerankEnabled}
                        labelledBy="search-rerank-label"
                        stateLabel={t(
                          rerankEnabled
                            ? "settings.search.reranking.on"
                            : "settings.search.reranking.off",
                        )}
                        disabled={rerankPending || rerankBusy}
                        onToggle={() => void toggleReranking()}
                      />
                    </div>
                  ) : undefined
                }
                idle={
                  <div className="search-start">
                    <div className="search-start-icon">
                      <Icon name={hasFolders ? "search" : "folder"} />
                    </div>
                    <h2>
                      {t(
                        hasFolders
                          ? "search.start.readyTitle"
                          : "search.start.setupTitle",
                      )}
                    </h2>
                    <p>
                      {t(
                        hasFolders
                          ? "search.start.readyBody"
                          : "search.start.setupBody",
                      )}
                    </p>
                    {!hasFolders && (
                      <button
                        className="primary"
                        onClick={() => void addFolder()}
                      >
                        {t("search.hero.action.addFolder")}
                      </button>
                    )}
                  </div>
                }
              />
            )}

            {view === "files" && (
              <FoldersView
                view={folders}
                onIndexDiagnostics={() => openSettings("index")}
                busy={indexing.pendingScope !== null}
                onAdd={() => void addFolder()}
                onRemove={removeRoot}
                onToggleWatch={toggleWatch}
                onRetryWatch={(id) => void indexingController.retryWatching(id)}
                onReindexRoot={(id) => void indexingController.reindex(id)}
                onReindexAll={() => void indexingController.reindexAll()}
                onPause={() => {
                  void indexingController.pause().then(() => {
                    void settingsController.refreshRouting();
                  });
                }}
                onResume={() => {
                  void indexingController.resume().then(() => {
                    void settingsController.refreshRouting();
                  });
                }}
                onFullSpeed={() => {
                  void indexingController.toggleFullSpeed().then(() => {
                    void settingsController.refreshRouting();
                  });
                }}
                onApplyFirstRun={() => void indexingController.applyFirstRun()}
                onRepair={() => void indexingController.repairAssets()}
                exclusions={exclusionsController}
                onPickSubfolder={(startAt) =>
                  api.pickFolder(t("folders.exclusions.dialog"), startAt)
                }
              />
            )}

            {view === "settings" && (
              <SettingsView
                key={settingsEntry.revision}
                initialDestination={settingsEntry.destination}
                controller={settingsController}
                exclusions={exclusionsController}
                status={status}
                health={folders.health}
                preference={preference}
                onPreference={setPreference}
                themePreference={theme.preference}
                onThemePreference={theme.setPreference}
                searchLimit={searchLimit}
                onSearchLimitChange={changeSearchLimit}
                probing={probing}
                onChoosePolicy={(policy) => chooseBackend(policy)}
                onRefreshStatus={() => void indexingController.refresh()}
              />
            )}
          </section>

          {preview && view === "search" && (
            <aside
              ref={previewRef}
              className="preview"
              aria-label={t("preview.kicker")}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.preventDefault();
                  closePreview();
                }
              }}
              onCopy={recordPreviewAction}
            >
              <div
                className="preview-resizer"
                role="separator"
                aria-orientation="vertical"
                aria-label={t("preview.action.resize")}
                title={t("preview.action.resize")}
                aria-valuemin={PREVIEW_MIN}
                aria-valuemax={maxPreviewWidth(contentWidth())}
                aria-valuenow={clampPreviewWidth(previewWidth, contentWidth())}
                tabIndex={0}
                onPointerDown={startPreviewResize}
                onKeyDown={onPreviewResizeKey}
                onDoubleClick={() => commitPreviewWidth(PREVIEW_DEFAULT)}
              />
              <PreviewPane
                hit={preview.hit}
                snippet={preview.snippet}
                marks={search.view?.marks}
                final={search.view?.is_final === true}
                searching={searching}
                document={selected}
                textContext={previewContext}
                previewInfo={previewInfo}
                previewPaneWidth={previewWidth}
                fetchPreviewPage={api.getPreviewPage}
                fetchPreviewPageHighlights={api.getPreviewPageHighlights}
                fetchPreviewMarkdown={api.getPreviewMarkdown}
                fetchPreviewHtml={api.getPreviewHtml}
                fetchPreviewOffice={api.getPreviewOffice}
                onClose={closePreview}
                onOpen={() => actOnPreview(openFile, preview.hit)}
                onReveal={() => actOnPreview(revealFile, preview.hit)}
                onOpenCopy={(docId) =>
                  actOnPreview(openFile, { doc_id: docId })
                }
                onRevealCopy={(docId) =>
                  actOnPreview(revealFile, { doc_id: docId })
                }
              />
            </aside>
          )}
        </div>

        <footer className="statusbar">
          <button
            type="button"
            className="status-left"
            onClick={() => setView("files")}
            title={t("status.openFolders")}
          >
            <span className={DOT_CLASS[statusBar.dot]} />
            <span>{t(statusBar.key, statusBarValues)}</span>
          </button>
          {statusBar.barPercent !== null && (
            <div className="progress">
              <div style={{ width: `${statusBar.barPercent}%` }} />
            </div>
          )}
          {cpuNotice && (
            <button
              type="button"
              className="status-cpu"
              onClick={() => openSettings("performance")}
              title={t(cpuNotice)}
            >
              {t("status.cpuInstead")}
            </button>
          )}
          <button
            ref={helpRef}
            type="button"
            className="icon-button status-help"
            aria-label={t("search.hero.action.tips")}
            title={t("search.hero.action.tips")}
            onClick={() => {
              openedHelp.current = true;
              setTour("search");
            }}
          >
            <Icon name="help" />
          </button>
        </footer>
      </main>

      <Toast
        notification={
          toast && { id: toast.id, message: noticeText(i18n, toast.notice) }
        }
        dismissLabel={t("common.action.dismiss")}
        onDismiss={dismissToast}
      />

      {tour !== null && (
        <Onboarding
          initialStep={tour}
          download={download}
          downloadAvailable={indexing.firstRun.plan !== null}
          folderCount={indexing.roots.length}
          calibrate={calibrate}
          benchmark={{
            running: settings.benchmarkRunning,
            report: settings.benchmarkReport,
            error: settings.benchmarkError,
          }}
          onCalibrate={() => void settingsController.runProviderBenchmark()}
          onSkipCalibration={() => void settingsController.discardCalibration()}
          onDownload={() => void indexingController.applyFirstRun()}
          onAddFolder={() => {
            void addFolder().then((added) => {
              if (added) closeTour();
            });
          }}
          onClose={closeTour}
        />
      )}
    </div>
  );
}

export default App;
