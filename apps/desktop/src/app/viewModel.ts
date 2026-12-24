// Shell view models (SPEC-0014-R54): the formatting and status derivation the
// app renders. Keeping them here — pure, with no React or Tauri import — leaves
// `App.tsx` to render view models and dispatch intents, and lets the rules be
// tested without a renderer or a runtime.
import type { ComponentRole, ComponentRoutingEntry } from "../api/types.ts";
import type { I18n, MessageKey, MessageValues } from "../i18n/messages.ts";
import { cleanPath } from "../lib/paths.ts";
import type {
  IndexHealth,
  IndexProgress,
  IndexSummary,
  Status,
} from "../types.ts";

/** A notice is re-rendered from its key, so it follows locale changes. */
export type Notice =
  { key: MessageKey; values?: MessageValues } | { summary: IndexSummary };

/**
 * What the user reads after choosing a provider policy (SPEC-0014-R82).
 *
 * `info` tells only where searches run. With WebGPU they may stay on the CPU
 * while indexing uses the GPU (SPEC-0012-R69), so that notice comes from the
 * routing, which names the provider of each task.
 */
export function backendNotice(
  policy: string,
  info: { backend: string; device: string },
  routing?: ComponentRoutingEntry[],
): Extract<Notice, { key: MessageKey }> {
  if (policy === "auto") return { key: "settings.backend.noticeAuto" };
  if (policy === "webgpu") return { key: webgpuNoticeKey(routing) };
  return {
    key: "settings.backend.noticeReady",
    values: { backend: info.backend, device: info.device },
  };
}

function webgpuNoticeKey(
  routing: ComponentRoutingEntry[] | undefined,
): MessageKey {
  const provider = (role: ComponentRole) =>
    routing?.find((entry) => entry.role === role)?.provider?.kind;
  const search = provider("query_embedding");
  const indexing = provider("indexing_embedding");
  if (search === undefined || indexing === undefined) {
    return "settings.backend.noticeWebgpu.selected";
  }
  if (indexing === "webgpu") {
    return search === "webgpu"
      ? "settings.backend.noticeWebgpu.both"
      : "settings.backend.noticeWebgpu.indexing";
  }
  return search === "webgpu"
    ? "settings.backend.noticeWebgpu.search"
    : "settings.backend.noticeWebgpu.none";
}

/** Only a missing timestamp is "never"; epoch zero is a valid time (§4.2). */
export function formatWhen(
  i18n: I18n,
  timestamp: number | null | undefined,
): string {
  if (timestamp === null || timestamp === undefined) {
    return i18n.t("common.time.never");
  }
  return i18n.dateTime(timestamp);
}

/** The localized summary of a finished index run. */
export function summaryText(i18n: I18n, summary: IndexSummary): string {
  const { t } = i18n;
  if (summary.cancelled) {
    return t("folders.notice.indexCancelled", {
      summary: i18n.list([
        t("common.count.files", { count: summary.files }),
        t("indexing.summary.chunks", { count: summary.chunks }),
      ]),
    });
  }
  const parts = [t("indexing.summary.updated", { count: summary.files })];
  if (summary.unchanged) {
    parts.push(t("indexing.summary.unchanged", { count: summary.unchanged }));
  }
  parts.push(t("indexing.summary.chunks", { count: summary.chunks }));
  if (summary.skipped) {
    parts.push(t("indexing.summary.skipped", { count: summary.skipped }));
  }
  if (summary.removed) {
    parts.push(t("indexing.summary.removed", { count: summary.removed }));
  }
  return i18n.list(parts);
}

/** The text of a notice, from its key or its index summary. */
/**
 * The level and key `log_ui_event` writes for one shown error or notice
 * (SPEC-0017-R14), or `null` for anything it does not log. Only the key
 * leaves the view; its interpolated values (which may name a folder) never do.
 */
export function uiLogEntry(
  shown: Notice | MessageKey,
): { level: "info" | "error"; key: string } | null {
  const key =
    typeof shown === "string" ? shown : "key" in shown ? shown.key : null;
  if (key === null) return null;
  if (key.startsWith("errors.")) return { level: "error", key };
  if (key.startsWith("folders.notice.")) return { level: "info", key };
  return null;
}

export function noticeText(i18n: I18n, notice: Notice): string {
  return "summary" in notice
    ? summaryText(i18n, notice.summary)
    : i18n.t(notice.key, notice.values);
}

/** The progress bar percentage; zero when there is no usable total. */
export function indexProgressPercent(
  progress: IndexProgress | null | undefined,
): number {
  if (!progress || progress.total <= 0) return 0;
  return Math.min(100, Math.round((progress.current / progress.total) * 100));
}

/** The localized health line, chosen from typed state only (v1 R8). */
export function healthMessageKey(
  health: IndexHealth | null | undefined,
): MessageKey {
  if (health?.indexing) return "common.state.working";
  if (!health || health.last_indexed_at === null) {
    return "folders.health.noActivity";
  }
  return "folders.health.state.idle";
}

/** A displayed path, or the localized "not found" fallback. */
export function pathValue(i18n: I18n, path: string | null | undefined): string {
  return path ? cleanPath(path) : i18n.t("common.status.notFound");
}

/** The active engine name, or the localized "not loaded" fallback. */
export function engineName(i18n: I18n, status: Status | null): string {
  return (
    status?.engine?.backend ??
    status?.backend_label ??
    i18n.t("common.status.notLoaded")
  );
}
