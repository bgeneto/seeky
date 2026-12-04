// The first-run welcome tour (SPEC-0014; ADR-0018). Pure TypeScript: the tour's
// steps, the one remembered flag, and the single download figure the tour and
// the Folders card show. Nothing here gates the app: the tour can be closed at
// any step, and keyword search works while the download runs (ADR-0018).
import type { MessageKey } from "../i18n/messages.ts";
import type { FirstRunPlanView } from "../provisioning/first-run.ts";
import {
  downloadProgress,
  type ProvisionView,
} from "../provisioning/status.ts";

/** The local preference that records a finished or skipped tour. */
export const ONBOARDING_KEY = "seeky.onboarding.v1";

export type OnboardingStep = "welcome" | "search" | "download" | "folder";

export const ONBOARDING_STEPS: readonly OnboardingStep[] = [
  "welcome",
  "search",
  "download",
  "folder",
];

/** One search tip: a localized example query and what it does. */
export type SearchTip = { example: MessageKey; description: MessageKey };

export const SEARCH_TIPS: readonly SearchTip[] = [
  {
    example: "search.tour.tips.plain.example",
    description: "search.tour.tips.plain.description",
  },
  {
    example: "search.tour.tips.phrase.example",
    description: "search.tour.tips.phrase.description",
  },
  {
    example: "search.tour.tips.boolean.example",
    description: "search.tour.tips.boolean.description",
  },
  {
    example: "search.tour.tips.require.example",
    description: "search.tour.tips.require.description",
  },
  {
    example: "search.tour.tips.ext.example",
    description: "search.tour.tips.ext.description",
  },
  {
    example: "search.tour.tips.folder.example",
    description: "search.tour.tips.folder.description",
  },
  {
    example: "search.tour.tips.date.example",
    description: "search.tour.tips.date.description",
  },
];

/** Whether the tour opens by itself: only until it is finished or skipped. */
export function onboardingDue(stored: string | null): boolean {
  return stored !== "done";
}

/**
 * The one download figure: every asset of the first-run set summed into a
 * single received/total pair, so the user sees one bar instead of a row per
 * file.
 *
 * The preview uses the first-run plan. Once downloading, the engine's
 * operation budget is authoritative.
 */
export type DownloadView = {
  /** Nothing is missing: semantic search can run. */
  ready: boolean;
  /** A download is running. */
  busy: boolean;
  received: number;
  total: number;
  /** Whole percent, or null before any byte is known. */
  percent: number | null;
  /** A localized failure message, or null. */
  errorKey: MessageKey | null;
};

export function downloadView(input: {
  plan: FirstRunPlanView | null;
  busy: boolean;
  errorKey: MessageKey | null;
  provisioning: ProvisionView;
}): DownloadView {
  const { plan, busy, provisioning } = input;
  const progress = downloadProgress(provisioning, plan?.downloadBytes);
  return {
    ready: plan !== null && plan.complete && !busy,
    busy,
    ...progress,
    total: busy ? progress.total : (plan?.downloadBytes ?? 0),
    percent:
      busy &&
      (provisioning.total !== undefined || provisioning.assets.length > 0)
        ? progress.percent
        : null,
    errorKey: input.errorKey ?? provisioning.failure?.key ?? null,
  };
}
