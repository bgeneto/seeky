// Settings workspace: its pages and how they open (SPEC-0014 R42, R112).
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import type { ExclusionsController } from "../exclusions/controller.ts";
import { useI18n } from "../i18n/I18nProvider.tsx";
import type { LocalePreference } from "../i18n/locale.ts";
import type { MessageKey } from "../i18n/messages.ts";
import type { HealthView } from "../indexing/status.ts";
import type { ThemePreference } from "../theme/theme.ts";
import type { Status } from "../types.ts";
import { AboutView } from "./AboutView.tsx";
import type { SettingsController } from "./controller.ts";
import { DiagnosticsView, type DiagnosticSection } from "./DiagnosticsView.tsx";
import { GeneralPage } from "./GeneralPage.tsx";
import { IndexingPage } from "./IndexingPage.tsx";
import { PacksPage } from "./PacksPage.tsx";
import { PerformancePage } from "./PerformancePage.tsx";
import { SearchPage } from "./SearchPage.tsx";

export type SettingsDestination = "general" | "performance" | "index";

export type SettingsViewProps = {
  controller: SettingsController;
  /** "Ignore by name" (R129); absent hides the control. */
  exclusions?: ExclusionsController;
  /** The shared `Status` view model, not a settings-local derivation (R48). */
  status: Status | null;
  /**
   * The shared Folders health view model (R36, R48). Its per-reason breakdown
   * is rendered under Index in Diagnostics.
   */
  health: HealthView;
  preference: LocalePreference;
  onPreference(preference: LocalePreference): void;
  themePreference: ThemePreference;
  onThemePreference(preference: ThemePreference): void;
  searchLimit: number;
  onSearchLimitChange(limit: number): void;
  /** The policy the app is probing, or `null` (R43). */
  probing: string | null;
  /** The app calls `probe_backend`, so a new session uses the policy. */
  onChoosePolicy(policy: string): void | Promise<void>;
  /**
   * Re-read the shared `Status`: installing or removing the WebGPU pack
   * changes `available_backends` while the app runs (SPEC-0012-R39).
   */
  onRefreshStatus?(): void;
  /** Where Settings opens; `index` is a section of Diagnostics. */
  initialDestination?: SettingsDestination;
};

type SettingsPage =
  | "general"
  | "search"
  | "indexing"
  | "performance"
  | "packs"
  | "diagnostics"
  | "about";

const SETTINGS_PAGES: Record<SettingsPage, MessageKey> = {
  general: "settings.navigation.general",
  search: "settings.navigation.search",
  indexing: "settings.navigation.indexing",
  performance: "settings.navigation.performance",
  packs: "settings.packs.title",
  // These two are for support; the style puts them at the end of the bar.
  diagnostics: "settings.navigation.diagnostics",
  about: "settings.about.title",
};

export function SettingsView({
  controller,
  exclusions,
  status,
  health,
  preference,
  onPreference,
  themePreference,
  onThemePreference,
  searchLimit,
  onSearchLimitChange,
  probing,
  onChoosePolicy,
  onRefreshStatus,
  initialDestination = "general",
}: SettingsViewProps) {
  const {
    i18n: { t },
  } = useI18n();
  const state = useSyncExternalStore(controller.subscribe, controller.getState);
  const [destination, setDestination] = useState<{
    page: SettingsPage;
    section: DiagnosticSection | null;
  }>(() =>
    initialDestination === "index"
      ? { page: "diagnostics", section: "index" }
      : { page: initialDestination, section: null },
  );
  const pageHeading = useRef<HTMLHeadingElement>(null);
  const pageRoot = useRef<HTMLDivElement>(null);

  useEffect(() => controller.start(), [controller]);

  // Pack changes can finish while another Settings page is selected.
  const webgpuInstalled = (state.packs ?? []).some(
    (pack) => pack.kind === "webgpu" && pack.installed,
  );
  const seenWebgpuInstalled = useRef(webgpuInstalled);
  useEffect(() => {
    if (seenWebgpuInstalled.current === webgpuInstalled) return;
    seenWebgpuInstalled.current = webgpuInstalled;
    onRefreshStatus?.();
  }, [webgpuInstalled, onRefreshStatus]);

  useLayoutEffect(() => {
    const scrollArea = pageRoot.current?.parentElement;
    if (scrollArea) scrollArea.scrollTop = 0;
    pageHeading.current?.focus({ preventScroll: true });
  }, [destination]);

  return (
    <div ref={pageRoot} className="page settings-workspace">
      <nav
        className="settings-navigation"
        aria-label={t("settings.navigation.label")}
      >
        {(Object.keys(SETTINGS_PAGES) as SettingsPage[]).map((page) => (
          <button
            key={page}
            type="button"
            className="nav-item"
            aria-current={destination.page === page ? "page" : undefined}
            onClick={() => {
              if (destination.page !== page)
                setDestination({ page, section: null });
            }}
          >
            {t(SETTINGS_PAGES[page])}
          </button>
        ))}
      </nav>
      <div className="settings-page-heading">
        <h2 ref={pageHeading} tabIndex={-1}>
          {t(SETTINGS_PAGES[destination.page])}
        </h2>
      </div>
      {destination.page === "general" && (
        <GeneralPage
          controller={controller}
          state={state}
          preference={preference}
          onPreference={onPreference}
          themePreference={themePreference}
          onThemePreference={onThemePreference}
          onOpenPerformance={() =>
            setDestination({ page: "performance", section: null })
          }
        />
      )}
      {destination.page === "search" && (
        <SearchPage
          controller={controller}
          state={state}
          searchLimit={searchLimit}
          onSearchLimitChange={onSearchLimitChange}
        />
      )}
      {destination.page === "indexing" && (
        <IndexingPage
          controller={controller}
          state={state}
          exclusions={exclusions}
        />
      )}
      {destination.page === "performance" && (
        <PerformancePage
          controller={controller}
          state={state}
          status={status}
          probing={probing}
          onChoosePolicy={onChoosePolicy}
          onShowBenchmark={() =>
            setDestination({ page: "diagnostics", section: "providers" })
          }
        />
      )}
      {destination.page === "packs" && (
        <PacksPage controller={controller} state={state} />
      )}
      {destination.page === "diagnostics" && (
        <DiagnosticsView
          controller={controller}
          state={state}
          status={status}
          health={health}
          initialSection={destination.section}
        />
      )}
      {destination.page === "about" && (
        <AboutView controller={controller} state={state} />
      )}
    </div>
  );
}
