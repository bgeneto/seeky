import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import "./App.css";
import { createDesktopApi, createIndexingApi } from "./api/desktop.ts";
import { tauriTransport } from "./api/tauri.ts";
import { Icon } from "./components/Icon.tsx";
import { useI18n } from "./i18n/I18nProvider";
import { LOCALE_PREFERENCES, type LocalePreference } from "./i18n/locale";
import type { I18n, MessageKey, MessageValues } from "./i18n/messages";
import { OPERATION_ERROR_KEYS } from "./i18n/operations";
import { createIndexingController } from "./indexing/controller.ts";
import { foldersView } from "./indexing/folders.ts";
import { FoldersView } from "./indexing/FoldersView.tsx";
import { progressView } from "./indexing/status.ts";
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
import { basename, cleanPath } from "./lib/paths.ts";
import { browserStorage, createPreferenceStore } from "./preferences";
import { createSearchController } from "./search/controller.ts";
import { SearchView } from "./search/SearchView.tsx";
import { isSearching } from "./search/store.ts";
import { useSearchState } from "./search/useSearchState.ts";
import { THEME_PREFERENCES, type ThemePreference } from "./theme/theme";
import { useTheme } from "./theme/ThemeProvider";
import type { DocumentView, SearchHit } from "./types";

type View = "search" | "files" | "settings";

/** A notice is re-rendered from its key, so it follows locale changes. */
type Notice = { key: MessageKey; values?: MessageValues };

const BACKENDS: readonly {
  id: string;
  label: MessageKey;
  detail: MessageKey;
  description: MessageKey;
}[] = [
  {
    id: "auto",
    label: "settings.backend.auto.label",
    detail: "settings.backend.auto.detail",
    description: "settings.backend.auto.description",
  },
  {
    id: "cpu",
    label: "settings.backend.cpu.label",
    detail: "settings.backend.cpu.detail",
    description: "settings.backend.cpu.description",
  },
  {
    id: "cuda",
    label: "settings.backend.cuda.label",
    detail: "settings.backend.cuda.detail",
    description: "settings.backend.cuda.description",
  },
  {
    id: "npu",
    label: "settings.backend.npu.label",
    detail: "settings.backend.npu.detail",
    description: "settings.backend.npu.description",
  },
];

const LOCALE_OPTIONS: Record<LocalePreference, MessageKey> = {
  system: "settings.locale.option.system",
  en: "settings.locale.option.en",
  pt: "settings.locale.option.pt",
};

const THEME_OPTIONS: Record<ThemePreference, MessageKey> = {
  system: "settings.theme.option.system",
  light: "settings.theme.option.light",
  dark: "settings.theme.option.dark",
};

const layoutStore = createPreferenceStore(browserStorage);

function noticeText(i18n: I18n, notice: Notice) {
  return i18n.t(notice.key, notice.values);
}

function escapeRegExp(value: string) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

function Highlighted({ text, query }: { text: string; query: string }) {
  const terms = useMemo(
    () =>
      query
        .split(/\s+/)
        .map((term) => term.trim())
        .filter((term) => term.length > 2)
        .slice(0, 6),
    [query],
  );
  if (!terms.length) return <>{text}</>;
  const pattern = new RegExp(`(${terms.map(escapeRegExp).join("|")})`, "gi");
  const isTerm = new RegExp(`^(?:${terms.map(escapeRegExp).join("|")})$`, "i");
  const parts = text.split(pattern);
  return (
    <>
      {parts.map((part, index) =>
        isTerm.test(part) ? <mark key={index}>{part}</mark> : part,
      )}
    </>
  );
}

function App() {
  const { i18n, preference, setPreference } = useI18n();
  const theme = useTheme();
  const { t } = i18n;
  const [view, setView] = useState<View>("search");
  // Raw IPC errors are diagnostic data; the UI shows an operation message (R8).
  const [error, setError] = useState<MessageKey | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [selected, setSelected] = useState<DocumentView | null>(null);
  const [probing, setProbing] = useState<string | null>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [previewWidth, setPreviewWidth] = useState(() =>
    parsePreviewWidth(layoutStore.read(PREVIEW_WIDTH_KEY)),
  );

  // The search view runs over the typed session client (SPEC-0014-R18-R30).
  const searchApi = useMemo(() => createDesktopApi(tauriTransport()), []);
  const searchController = useMemo(
    () => createSearchController(searchApi),
    [searchApi],
  );
  const search = useSearchState(searchController);
  const query = search.draft;
  const searching = isSearching(search);

  // The Folders screen runs over the typed indexing client (R31-R36).
  const indexingApi = useMemo(() => createIndexingApi(tauriTransport()), []);
  const indexingController = useMemo(
    () => createIndexingController(indexingApi),
    [indexingApi],
  );
  const indexing = useIndexingState(indexingController);
  const status = indexing.status;
  const health = status?.health;
  const progress = indexing.progress;
  const bar = progressView(progress);
  const folders = useMemo(
    () =>
      foldersView({
        roots: indexing.roots,
        coverage: indexing.index?.coverage ?? [],
        index: indexing.index?.status ?? null,
        governor: indexing.governor,
        health: health ?? null,
        capabilities: indexing.capabilities,
        provisioning: indexing.provisioning,
        pendingScope: indexing.pendingScope,
        progress: indexing.progress,
      }),
    [indexing],
  );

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
    // The controller owns `get_status`, `list_roots`, `get_index_status`, and
    // every indexing channel, and polls the cheap snapshots (R31, R36).
    void indexingController.start();
    const timer = window.setInterval(() => {
      void indexingController.refresh();
    }, 2000);
    return () => {
      window.clearInterval(timer);
      indexingController.stop();
    };
  }, [indexingController]);

  useEffect(() => {
    void searchController.refreshCapabilities();
  }, [searchController]);

  useEffect(() => {
    if (view !== "search") {
      setSelected(null);
      // Leaving the view cancels the session and drops the slot (§5.6).
      searchController.leave();
    }
  }, [view, searchController]);

  useEffect(() => () => searchController.dispose(), [searchController]);

  async function addFolder() {
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: t("folders.dialog.addTitle"),
      });
      if (!picked || Array.isArray(picked)) return;
      await indexingController.addRoot(picked);
      setView("files");
    } catch {
      setError(OPERATION_ERROR_KEYS.addFolder);
    }
  }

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
      const info = await invoke<{
        backend: string;
        device: string;
        model: string;
      }>("probe_backend", { backend });
      await indexingController.refresh();
      setNotice({
        key: "settings.backend.noticeReady",
        values: { backend: info.backend, device: info.device },
      });
    } catch {
      setError(OPERATION_ERROR_KEYS.probeBackend);
      await indexingController.refresh();
    } finally {
      setProbing(null);
    }
  }

  async function openDocument(hit: SearchHit) {
    try {
      const doc = await invoke<DocumentView | null>("get_document", {
        id: hit.doc_id,
      });
      setSelected(doc);
      if (!doc) setError("errors.document.notFound");
    } catch {
      setError(OPERATION_ERROR_KEYS.loadPreview);
    }
  }

  async function openFile() {
    if (!selected) return;
    try {
      await invoke("open_document", { id: selected.id });
    } catch {
      setError(OPERATION_ERROR_KEYS.openFile);
    }
  }

  const counts = status?.counts;
  const documents = counts?.documents ?? 0;
  const chunks = counts?.chunks ?? 0;
  const engineName =
    status?.engine?.backend ??
    status?.backend_label ??
    t("common.status.notLoaded");
  // The Folders controller owns its own notices and errors; one banner shows
  // whichever arrived last, and dismissing clears both.
  const bannerError = error ?? indexing.error;
  const bannerNotice = notice ?? indexing.notice;

  function pathValue(path: string | null | undefined) {
    return path ? cleanPath(path) : t("common.status.notFound");
  }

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
          <div className="backend-card-value">{engineName}</div>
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
        <header className="topbar">
          <div className="searchbox">
            <Icon name="search" />
            <input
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

        {bannerError && (
          <div className="banner error">
            <span>{t(bannerError)}</span>
            <button
              onClick={() => {
                setError(null);
                indexingController.dismissError();
              }}
            >
              {t("common.action.dismiss")}
            </button>
          </div>
        )}
        {bannerNotice && (
          <div className="banner notice">
            <span>{noticeText(i18n, bannerNotice)}</span>
            <button
              onClick={() => {
                setNotice(null);
                indexingController.dismissNotice();
              }}
            >
              {t("common.action.dismiss")}
            </button>
          </div>
        )}

        <div
          ref={contentRef}
          className={
            selected && view === "search" ? "content with-preview" : "content"
          }
          style={{ "--preview-width": `${previewWidth}px` } as CSSProperties}
        >
          <section className="results-area">
            {view === "search" && (
              <>
                {!query.trim() && (
                  <div className="hero">
                    <div className="hero-kicker">{t("search.hero.kicker")}</div>
                    <h1>{t("search.hero.title")}</h1>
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
                    onOpenPreview={openDocument}
                  />
                )}
              </>
            )}

            {view === "files" && (
              <FoldersView
                view={folders}
                busy={indexing.pendingScope !== null}
                onAdd={() => void addFolder()}
                onRemove={removeRoot}
                onToggleWatch={toggleWatch}
                onReindexRoot={(id) => void indexingController.reindex(id)}
                onReindexAll={() => void indexingController.reindexAll()}
                onCancel={() => void indexingController.cancelIndex()}
                onPause={() => void indexingController.pause()}
                onResume={() => void indexingController.resume()}
                onFullSpeed={() => void indexingController.fullSpeed()}
              />
            )}

            {view === "settings" && (
              <div className="page">
                <div className="page-head">
                  <div>
                    <div className="eyebrow">{t("settings.eyebrow")}</div>
                    <h2>{t("settings.title")}</h2>
                    <p>{t("settings.description")}</p>
                  </div>
                </div>

                <div className="backend-grid">
                  {BACKENDS.map((backend) => {
                    const available =
                      backend.id === "auto" ||
                      backend.id === "cpu" ||
                      status?.available_backends.includes(backend.id);
                    const selected = (status?.backend ?? "auto") === backend.id;
                    return (
                      <button
                        key={backend.id}
                        className={`backend-option ${selected ? "selected" : ""} ${!available ? "unavailable" : ""}`}
                        onClick={() => chooseBackend(backend.id)}
                        disabled={!available || Boolean(probing)}
                      >
                        <div className="backend-option-head">
                          <strong>{t(backend.label)}</strong>
                          {selected && (
                            <span className="pill">
                              {t("settings.backend.active")}
                            </span>
                          )}
                          {!available && (
                            <span className="pill muted">
                              {t("settings.backend.unavailable")}
                            </span>
                          )}
                        </div>
                        <div className="backend-option-detail">
                          {t(backend.detail)}
                        </div>
                        <p>{t(backend.description)}</p>
                        {probing === backend.id && (
                          <span className="spinner inline" />
                        )}
                      </button>
                    );
                  })}
                </div>

                <div className="settings-grid">
                  <div className="setting-card">
                    <div className="panel-heading">
                      {t("settings.engine.title")}
                    </div>
                    {status?.engine ? (
                      <dl>
                        <dt>{t("settings.engine.backend")}</dt>
                        <dd>{status.engine.backend}</dd>
                        <dt>{t("settings.engine.device")}</dt>
                        <dd>{status.engine.device}</dd>
                        <dt>{t("settings.engine.model")}</dt>
                        <dd>{status.engine.model}</dd>
                        <dt>{t("settings.engine.shape")}</dt>
                        <dd>{status.engine.detail}</dd>
                      </dl>
                    ) : (
                      <p className="muted">{t("settings.engine.empty")}</p>
                    )}
                  </div>
                  <div className="setting-card">
                    <div className="panel-heading">
                      {t("settings.index.title")}
                    </div>
                    <dl>
                      <dt>{t("settings.index.documents")}</dt>
                      <dd>{i18n.number(documents)}</dd>
                      <dt>{t("settings.index.chunks")}</dt>
                      <dd>{i18n.number(chunks)}</dd>
                      <dt>{t("settings.index.embeddings")}</dt>
                      <dd>{i18n.number(counts?.embeddings ?? 0)}</dd>
                      <dt>{t("settings.index.roots")}</dt>
                      <dd>{i18n.number(counts?.roots ?? 0)}</dd>
                    </dl>
                  </div>
                  <div className="setting-card">
                    <div className="panel-heading">
                      {t("settings.preferences.title")}
                    </div>
                    <label className="preference-row">
                      <span>{t("settings.locale.label")}</span>
                      <select
                        value={preference}
                        onChange={(event) =>
                          setPreference(event.target.value as LocalePreference)
                        }
                      >
                        {LOCALE_PREFERENCES.map((option) => (
                          <option
                            key={option}
                            value={option}
                            lang={option === "system" ? undefined : option}
                          >
                            {t(LOCALE_OPTIONS[option])}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label className="preference-row">
                      <span>{t("settings.theme.label")}</span>
                      <select
                        value={theme.preference}
                        onChange={(event) =>
                          theme.setPreference(
                            event.target.value as ThemePreference,
                          )
                        }
                      >
                        {THEME_PREFERENCES.map((option) => (
                          <option key={option} value={option}>
                            {t(THEME_OPTIONS[option])}
                          </option>
                        ))}
                      </select>
                    </label>
                  </div>
                  <div className="setting-card wide">
                    <div className="panel-heading">
                      {t("settings.paths.title")}
                    </div>
                    <dl>
                      <dt>{t("settings.paths.embeddingModel")}</dt>
                      <dd className="path">{pathValue(status?.model_root)}</dd>
                      <dt>{t("settings.paths.openvinoIr")}</dt>
                      <dd className="path">{pathValue(status?.npu_model)}</dd>
                      <dt>{t("settings.paths.pdfium")}</dt>
                      <dd className="path">{pathValue(status?.pdfium)}</dd>
                      <dt>{t("settings.paths.database")}</dt>
                      <dd className="path">{pathValue(status?.db_path)}</dd>
                    </dl>
                  </div>
                </div>

                <div className="callout">
                  <Icon name="bolt" />
                  <div>
                    <strong>{t("settings.backendNotes.title")}</strong>
                    <p>{t("settings.backendNotes.body")}</p>
                  </div>
                </div>
              </div>
            )}
          </section>

          {selected && view === "search" && (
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
              <div className="preview-head">
                <div>
                  <div className="preview-kicker">{t("preview.kicker")}</div>
                  <h3>{selected.title}</h3>
                  <div className="preview-path">{cleanPath(selected.path)}</div>
                </div>
                <button
                  className="icon-button"
                  onClick={() => setSelected(null)}
                  aria-label={t("preview.action.close")}
                >
                  <Icon name="x" />
                </button>
              </div>
              <div className="preview-meta">
                <span>{selected.ext.toUpperCase()}</span>
                <span>{i18n.bytes(selected.size)}</span>
                <span>{i18n.date(selected.modified)}</span>
              </div>
              <div className="preview-body">
                <Highlighted
                  text={selected.content.slice(0, 12000)}
                  query={query}
                />
              </div>
              <div className="preview-foot">
                <button className="primary" onClick={openFile}>
                  {t("preview.action.openFile")}
                  <Icon name="arrow" />
                </button>
              </div>
            </aside>
          )}
        </div>

        <footer className="statusbar">
          <div className="status-left">
            <span className="dot" />
            {progress || health?.indexing ? (
              <span>
                {progress
                  ? `${t("status.indexingFolder", { folder: basename(progress.file) })} · ${t(bar?.phaseKey ?? "common.state.working")}`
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
          {bar?.percent !== null && bar?.percent !== undefined && (
            <div className="progress">
              <div style={{ width: `${bar.percent}%` }} />
            </div>
          )}
          <div className="status-right">
            <span>{engineName}</span>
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
