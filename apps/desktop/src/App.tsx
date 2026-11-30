import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import "./App.css";
import type { DesktopApi } from "./api/desktop.ts";
import type { HitSnippet } from "./api/types.ts";
import {
  engineName,
  formatWhen,
  healthMessageKey,
  indexProgressPercent,
  noticeText,
  type Notice,
} from "./app/viewModel.ts";
import { Icon } from "./components/Icon.tsx";
import { useI18n } from "./i18n/I18nProvider";
import type { MessageKey } from "./i18n/messages";
import { OPERATION_ERROR_KEYS, progressPhaseKey } from "./i18n/operations";
import {
  PREVIEW_DEFAULT,
  PREVIEW_MIN,
  PREVIEW_WIDTH_KEY,
  clampPreviewWidth,
  keyboardResize,
  maxPreviewWidth,
  parsePreviewWidth,
} from "./layout/previewWidth";
import { basename, cleanPath } from "./lib/paths.ts";
import { PreviewPane } from "./preview/PreviewPane.tsx";
import { browserStorage, createPreferenceStore } from "./preferences";
import type { ResultRow } from "./search/emissions.ts";
import { createSearchController } from "./search/controller.ts";
import { SearchView } from "./search/SearchView.tsx";
import { isSearching } from "./search/store.ts";
import { useSearchState } from "./search/useSearchState.ts";
import { createSettingsController } from "./settings/controller.ts";
import { SettingsView } from "./settings/SettingsView.tsx";
import { useTheme } from "./theme/ThemeProvider";
import type {
  DocumentView,
  IndexProgress,
  Root,
  SearchHit,
  Status,
} from "./types";

type View = "search" | "files" | "settings";

/** The hit the preview shows, kept by identity across emissions (R50). */
type PreviewTarget = {
  key: string;
  hit: SearchHit;
  snippet: HitSnippet | null;
};

const SUPPORTED_TYPES: readonly [MessageKey, MessageKey][] = [
  ["folders.supported.pdf.label", "folders.supported.pdf"],
  ["folders.supported.docx.label", "folders.supported.docx"],
  ["folders.supported.xlsx.label", "folders.supported.xlsx"],
  ["folders.supported.pptx.label", "folders.supported.pptx"],
  ["folders.supported.text.label", "folders.supported.text"],
  ["folders.supported.html.label", "folders.supported.html"],
  ["folders.supported.code.label", "folders.supported.code"],
];

const layoutStore = createPreferenceStore(browserStorage);

function App({ api }: { api: DesktopApi }) {
  const { i18n, preference, setPreference } = useI18n();
  const theme = useTheme();
  const { t } = i18n;
  const [status, setStatus] = useState<Status | null>(null);
  const [view, setView] = useState<View>("search");
  // Raw IPC errors are diagnostic data; the UI shows an operation message (R8).
  const [error, setError] = useState<MessageKey | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [selected, setSelected] = useState<DocumentView | null>(null);
  // The preview target: a hit identity plus the snippet of its last emission
  // (R49, R50). It follows the identity, so a reorder never shows the wrong
  // snippet and a later emission's snippet replaces an earlier one.
  const [preview, setPreview] = useState<PreviewTarget | null>(null);
  // Ignores a `get_document` reply for a hit the user has already replaced.
  const previewRequest = useRef(0);
  const [progress, setProgress] = useState<IndexProgress | null>(null);
  const [indexing, setIndexing] = useState<string | null>(null);
  const [probing, setProbing] = useState<string | null>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [previewWidth, setPreviewWidth] = useState(() =>
    parsePreviewWidth(layoutStore.read(PREVIEW_WIDTH_KEY)),
  );

  // The search view runs over the injected typed client (SPEC-0014-R18-R30).
  const searchController = useMemo(() => createSearchController(api), [api]);
  const search = useSearchState(searchController);
  // The Settings surface's diagnostics/offer controller (R42-R44); it lives
  // for the app session so the one GPU offer is dismissed once (R44).
  const settingsController = useMemo(
    () => createSettingsController(api),
    [api],
  );
  const query = search.draft;
  const searching = isSearching(search);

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

  async function refresh() {
    try {
      const next = await api.getStatus();
      setStatus(next);
    } catch {
      setError(OPERATION_ERROR_KEYS.refresh);
    }
  }

  useEffect(() => {
    void refresh();
    const progressListener = api.onIndexProgress((payload) => {
      setProgress(payload);
    });
    const healthListener = api.onIndexHealth((health) => {
      setStatus((current) => (current ? { ...current, health } : current));
      if (!health.indexing) {
        void refresh();
      }
    });
    const timer = window.setInterval(() => {
      void refresh();
    }, 2000);
    return () => {
      progressListener.then((unlisten) => unlisten()).catch(() => undefined);
      healthListener.then((unlisten) => unlisten()).catch(() => undefined);
      window.clearInterval(timer);
    };
  }, [api]);

  useEffect(() => {
    void searchController.refreshCapabilities();
  }, [searchController]);

  // R59/§5.12: a SearchBusy notice sends focus back to the query input.
  useEffect(() => {
    if (search.busy) document.getElementById("search-query")?.focus();
  }, [search.busy]);

  useEffect(() => {
    if (view !== "search") {
      setSelected(null);
      setPreview(null);
      previewRequest.current += 1;
      // Leaving the view cancels the session and drops the slot (§5.6).
      searchController.leave();
    }
  }, [view, searchController]);

  // R50: across emissions the preview follows the hit's identity, so it picks
  // up the snippet of a later emission (and never the snippet of the row that
  // now occupies the hit's old position).
  useEffect(() => {
    setPreview((current) => {
      if (current === null) return current;
      const row = search.view?.rows.find(
        (candidate) => candidate.key === current.key,
      );
      if (row === undefined) return current;
      if (row.hit === current.hit && row.snippet === current.snippet) {
        return current;
      }
      return { key: row.key, hit: row.hit, snippet: row.snippet };
    });
  }, [search.view]);

  useEffect(() => () => searchController.dispose(), [searchController]);
  useEffect(() => () => settingsController.dispose(), [settingsController]);

  async function addFolder() {
    try {
      const picked = await api.pickFolder(t("folders.dialog.addTitle"));
      if (!picked) return;
      const root = await api.addRoot(picked);
      await refresh();
      setView("files");
      setNotice({
        key: root.watch_enabled
          ? "folders.notice.addedWatching"
          : "folders.notice.addedWatchFailed",
      });
    } catch {
      setError(OPERATION_ERROR_KEYS.addFolder);
    }
  }

  async function removeRoot(root: Root) {
    try {
      await api.removeRoot(root.id);
      await refresh();
      setNotice({
        key: "folders.notice.removed",
        values: { folder: cleanPath(root.path) },
      });
    } catch {
      setError(OPERATION_ERROR_KEYS.removeFolder);
    }
  }

  async function toggleWatch(root: Root) {
    try {
      const updated = await api.setRootWatching(root.id, !root.watch_enabled);
      await refresh();
      setNotice({
        key: updated.watch_enabled
          ? "folders.notice.watchResumed"
          : "folders.notice.watchPaused",
        values: { folder: basename(updated.path) },
      });
    } catch {
      setError(OPERATION_ERROR_KEYS.watch);
      await refresh();
    }
  }

  async function indexRoot(root: Root) {
    setIndexing(root.path);
    setError(null);
    setNotice(null);
    setProgress({
      phase: "scan",
      current: 0,
      total: 0,
      file: root.path,
      message: "",
    });
    try {
      const summary = await api.startIndex(root.path);
      setNotice({ summary });
      await refresh();
    } catch {
      setError(OPERATION_ERROR_KEYS.startIndex);
    } finally {
      setIndexing(null);
      setProgress(null);
    }
  }

  async function cancelIndexing() {
    try {
      await api.cancelIndex();
      setNotice({ key: "folders.notice.cancelRequested" });
    } catch {
      setError(OPERATION_ERROR_KEYS.cancelIndex);
    }
  }

  async function chooseBackend(backend: string) {
    setProbing(backend);
    setError(null);
    try {
      const info = await api.probeBackend(backend);
      await refresh();
      setNotice({
        key: "settings.backend.noticeReady",
        values: { backend: info.backend, device: info.device },
      });
    } catch {
      setError(OPERATION_ERROR_KEYS.probeBackend);
      await refresh();
    } finally {
      setProbing(null);
    }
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
      if (row.snippet === null) setError(OPERATION_ERROR_KEYS.loadPreview);
    }
  }

  /** Closes the preview, drops any pending reply, and restores focus (R58). */
  function closePreview() {
    previewRequest.current += 1;
    setPreview(null);
    setSelected(null);
    // The results list is the control that opened the preview; it is one tab
    // stop, so focusing it keeps the selected row reachable.
    document.getElementById("search-results")?.focus();
  }

  /** R52: the primary action; the shell opens an allowlisted document. */
  async function openPreviewDocument() {
    if (preview === null) return;
    try {
      await api.openDocument(preview.hit.doc_id);
    } catch {
      setError(OPERATION_ERROR_KEYS.openFile);
    }
  }

  /** R52: the secondary action; the shell always reveals the document. */
  async function revealPreviewDocument() {
    if (preview === null) return;
    try {
      await api.revealDocument(preview.hit.doc_id);
    } catch {
      setError(OPERATION_ERROR_KEYS.openFile);
    }
  }

  const counts = status?.counts;
  const health = status?.health;
  const documents = counts?.documents ?? 0;
  const chunks = counts?.chunks ?? 0;
  const progressPercent = indexProgressPercent(progress);
  const engineLabel = engineName(i18n, status);

  return (
    <div className="shell">
      <aside className="sidebar">
        <div className="brand">
          <span className="brand-mark">s</span>
          <span className="brand-name">
            seeky<span className="brand-dot">.</span>
          </span>
        </div>
        <div className="brand-tag">{t("common.brand.tagline")}</div>

        <nav className="nav">
          <button
            className={view === "search" ? "nav-item active" : "nav-item"}
            onClick={() => setView("search")}
          >
            <Icon name="search" />
            {t("nav.search")}
          </button>
          <button
            className={view === "files" ? "nav-item active" : "nav-item"}
            onClick={() => setView("files")}
          >
            <Icon name="folder" />
            {t("nav.folders")}
          </button>
          <button
            className={view === "settings" ? "nav-item active" : "nav-item"}
            onClick={() => setView("settings")}
          >
            <Icon name="sliders" />
            {t("nav.settings")}
          </button>
        </nav>

        <div className="sidebar-spacer" />
        <div className="backend-card">
          <div className="backend-card-label">
            <Icon name="bolt" />
            {t("common.inference.label")}
          </div>
          <div className="backend-card-value">{engineLabel}</div>
          <div className="backend-card-detail">
            {status?.engine?.detail ?? t("common.status.notLoaded")}
          </div>
        </div>
        <div className="sidebar-foot">
          <span>{t("common.count.files", { count: documents })}</span>
          <span>{t("common.count.chunks", { count: chunks })}</span>
        </div>
      </aside>

      <main className="main">
        {/* R58: every view shares one h1 and one heading order. */}
        <h1 className="sr-only">{t("window.title")}</h1>
        <header className="topbar">
          <div className="searchbox">
            <Icon name="search" />
            <input
              id="search-query"
              value={query}
              onChange={(event) =>
                searchController.setDraft(event.target.value)
              }
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  void searchController.submit();
                } else if (event.key === "Escape") {
                  event.preventDefault();
                  void searchController.escape();
                }
              }}
              placeholder={t("search.input.placeholder")}
              spellCheck={false}
              autoFocus
            />
            {searching && <span className="spinner" />}
            {query && !searching && (
              <button
                className="clear"
                onClick={() => void searchController.clear()}
                aria-label={t("search.input.action.clear")}
              >
                <Icon name="x" />
              </button>
            )}
          </div>
          <button className="ghost-button" onClick={() => setView("files")}>
            <Icon name="folder" />
            {t("search.action.addFolder")}
          </button>
        </header>

        {error && (
          <div className="banner error" role="alert">
            <span>{t(error)}</span>
            <button type="button" onClick={() => setError(null)}>
              {t("common.action.dismiss")}
            </button>
          </div>
        )}
        {notice && (
          <div className="banner notice" role="status">
            <span>{noticeText(i18n, notice)}</span>
            <button type="button" onClick={() => setNotice(null)}>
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
          <section className="results-area">
            {view === "search" && (
              <>
                {!query.trim() && (
                  <div className="hero">
                    <div className="hero-kicker">{t("search.hero.kicker")}</div>
                    <h2>{t("search.hero.title")}</h2>
                    <p>{t("search.hero.body")}</p>
                    <div className="hero-actions">
                      <button className="primary" onClick={addFolder}>
                        {t("search.hero.action.addFolder")}
                      </button>
                      <button
                        className="secondary"
                        onClick={() => setView("settings")}
                      >
                        {t("search.hero.action.chooseBackend")}
                      </button>
                    </div>
                    <div className="hero-stats">
                      <div>
                        <strong>{i18n.number(documents)}</strong>
                        <span>{t("search.hero.stats.filesIndexed")}</span>
                      </div>
                      <div>
                        <strong>{i18n.number(chunks)}</strong>
                        <span>{t("search.hero.stats.semanticChunks")}</span>
                      </div>
                      <div>
                        <strong>
                          {status?.engine?.backend ??
                            t("common.status.notAvailable")}
                        </strong>
                        <span>{t("search.hero.stats.activeBackend")}</span>
                      </div>
                    </div>
                  </div>
                )}

                {query.trim() && (
                  <SearchView
                    controller={searchController}
                    onOpenPreview={openPreview}
                    roots={status?.roots ?? []}
                  />
                )}
              </>
            )}

            {view === "files" && (
              <div className="page">
                <div className="page-head">
                  <div>
                    <div className="eyebrow">{t("folders.eyebrow")}</div>
                    <h2>{t("folders.title")}</h2>
                    <p>{t("folders.description")}</p>
                  </div>
                  <button className="primary" onClick={addFolder}>
                    <Icon name="folder" />
                    {t("folders.action.add")}
                  </button>
                </div>

                <div className="root-list">
                  {status?.roots.length === 0 && (
                    <div className="empty-state">
                      <Icon name="folder" />
                      <h3>{t("folders.empty.title")}</h3>
                      <p>{t("folders.empty.body")}</p>
                    </div>
                  )}
                  {status?.roots.map((root) => (
                    <div className="root-card" key={root.id}>
                      <div className="root-icon">
                        <Icon name="folder" />
                      </div>
                      <div className="root-body">
                        <div className="root-title">{basename(root.path)}</div>
                        <div className="root-path">{cleanPath(root.path)}</div>
                        <div className="root-meta">
                          {t("folders.root.meta.documents", {
                            count: root.documents,
                          })}{" "}
                          ·{" "}
                          {root.documents > 0
                            ? t("folders.root.status.indexed")
                            : t("folders.root.status.readyToIndex")}
                        </div>
                      </div>
                      <div className="root-actions">
                        <button
                          className={`watch-button ${root.watch_enabled ? "on" : ""}`}
                          onClick={() => toggleWatch(root)}
                          aria-pressed={root.watch_enabled}
                          title={
                            root.watch_enabled
                              ? t("folders.root.action.pauseWatching")
                              : t("folders.root.action.resumeWatching")
                          }
                        >
                          <span className="watch-dot" />
                          {root.watch_enabled
                            ? t("common.state.watching")
                            : t("common.state.paused")}
                        </button>
                        <button
                          className="secondary"
                          onClick={() => indexRoot(root)}
                          disabled={
                            Boolean(indexing) || Boolean(health?.indexing)
                          }
                        >
                          {indexing === root.path
                            ? t("folders.root.action.indexing")
                            : root.documents > 0
                              ? t("folders.root.action.reindex")
                              : t("folders.root.action.index")}
                        </button>
                        <button
                          className="icon-button"
                          onClick={() => removeRoot(root)}
                          aria-label={t("folders.root.action.remove")}
                        >
                          <Icon name="x" />
                        </button>
                      </div>
                    </div>
                  ))}
                </div>

                <div className="health-panel">
                  <div className="health-heading">
                    <div>
                      <div className="panel-heading">
                        {t("folders.health.title")}
                      </div>
                      <p>{t(healthMessageKey(health))}</p>
                    </div>
                    <div className="health-actions">
                      {health?.indexing && (
                        <button
                          className="ghost-button"
                          onClick={cancelIndexing}
                        >
                          {t("folders.health.action.cancel")}
                        </button>
                      )}
                      <span
                        className={`health-state ${health?.indexing ? "busy" : ""}`}
                      >
                        {health?.indexing
                          ? t("common.state.indexing")
                          : t("folders.health.state.idle")}
                      </span>
                    </div>
                  </div>
                  <div className="health-grid">
                    <div>
                      <span>{t("folders.health.watcher.label")}</span>
                      <strong>
                        {health?.watching
                          ? t("folders.health.watcher.watching", {
                              count: health.watched_roots,
                            })
                          : t("common.state.paused")}
                      </strong>
                    </div>
                    <div>
                      <span>{t("folders.health.pending")}</span>
                      <strong>{i18n.number(health?.pending ?? 0)}</strong>
                    </div>
                    <div>
                      <span>{t("folders.health.lastIndexed")}</span>
                      <strong>
                        {formatWhen(i18n, health?.last_indexed_at)}
                      </strong>
                    </div>
                    <div>
                      <span>{t("folders.health.skippedErrors")}</span>
                      <strong>
                        {i18n.number(health?.skipped ?? 0)} /{" "}
                        {i18n.number(health?.errors ?? 0)}
                      </strong>
                    </div>
                  </div>
                  {health?.current_file && (
                    <div className="health-current">
                      {t("folders.health.processing")}{" "}
                      <code>{cleanPath(health.current_file)}</code>
                    </div>
                  )}
                  {health?.last_error && (
                    <div className="health-error">
                      {t("folders.health.lastError")}
                    </div>
                  )}
                  {health && health.details.length > 0 && (
                    <div className="health-details">
                      {t("folders.health.recentIssues", {
                        count: health.details.length,
                      })}
                    </div>
                  )}
                  <p className="health-hint">{t("folders.health.hint")}</p>
                </div>

                <div className="type-panel">
                  <div className="panel-heading">
                    {t("folders.supported.title")}
                  </div>
                  <div className="type-grid">
                    {SUPPORTED_TYPES.map(([label, detail]) => (
                      <div className="type-chip" key={label}>
                        <strong>{t(label)}</strong>
                        <span>{t(detail)}</span>
                      </div>
                    ))}
                  </div>
                </div>

                <div className="callout">
                  <Icon name="database" />
                  <div>
                    <strong>{t("folders.how.title")}</strong>
                    <p>{t("folders.how.body")}</p>
                  </div>
                </div>
              </div>
            )}

            {view === "settings" && (
              <SettingsView
                controller={settingsController}
                status={status}
                preference={preference}
                onPreference={setPreference}
                themePreference={theme.preference}
                onThemePreference={theme.setPreference}
                probing={probing}
                onChoosePolicy={(policy) => void chooseBackend(policy)}
              />
            )}
          </section>

          {preview && view === "search" && (
            <aside className="preview">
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
                document={selected}
                onClose={closePreview}
                onOpen={() => void openPreviewDocument()}
                onReveal={() => void revealPreviewDocument()}
              />
            </aside>
          )}
        </div>

        <footer className="statusbar">
          <div className="status-left">
            <span className="dot" />
            {indexing || health?.indexing ? (
              <span>
                {indexing
                  ? `${t("status.indexingFolder", { folder: basename(indexing) })} · ${t(progressPhaseKey(progress?.phase))}`
                  : `${t("status.watching")} · ${
                      health?.current_file
                        ? cleanPath(health.current_file)
                        : t("common.state.applyingChanges")
                    }`}
              </span>
            ) : (
              <span>
                {t("status.filesSearchable", { count: documents })} ·{" "}
                {t("common.count.chunks", { count: chunks })}
              </span>
            )}
          </div>
          {indexing && (
            <div className="progress">
              <div style={{ width: `${progressPercent}%` }} />
            </div>
          )}
          <div className="status-right">
            <span>{engineLabel}</span>
            <span className="status-sep">·</span>
            <span>
              {status?.engine?.detail ?? t("common.status.notAvailable")}
            </span>
          </div>
        </footer>
      </main>
    </div>
  );
}

export default App;
