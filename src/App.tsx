import { Suspense, lazy, useEffect, type ComponentType } from "react";
import { I18nProvider, initialLanguage } from "@/i18n";
import { useApiEvents, useActionCounts, useSettings } from "@/lib/api/hooks";
import { useApplyTheme, storedTheme } from "@/lib/theme";
import { navigate, useRoute, type PageId } from "@/lib/router";
import { useHotkey, useLocalPref, useMediaQuery } from "@/lib/hooks";
import { setUi } from "@/lib/ui-store";
import { useServerPause } from "@/lib/controls";
import { Spinner, Toaster, TooltipProvider } from "@/components/ui";
import { Sidebar } from "@/components/shell/Sidebar";
import { CommandPalette } from "@/components/shell/CommandPalette";
import { ShortcutsOverlay } from "@/components/shell/ShortcutsOverlay";
import { UpdateDialog } from "@/components/shell/UpdateDialog";
import { ErrorBoundary } from "@/components/shell/ErrorBoundary";
import { ALL_NAV_ITEMS } from "@/components/shell/nav";
import QueuePage from "@/pages/queue";

// The queue is the start page and ships in the main chunk; the other pages load on first visit.
const ActivityPage = lazy(() => import("@/pages/activity"));
const MailPage = lazy(() => import("@/pages/mail"));
const FoldersPage = lazy(() => import("@/pages/folders"));
const TelegramPage = lazy(() => import("@/pages/telegram"));
const ToolsPage = lazy(() => import("@/pages/tools"));
const GuidelinesPage = lazy(() => import("@/pages/guidelines"));
const TagsPage = lazy(() => import("@/pages/tags"));
const KeysPage = lazy(() => import("@/pages/keys"));
const SettingsPage = lazy(() => import("@/pages/settings"));

const PAGES: Record<PageId, ComponentType> = {
  queue: QueuePage,
  activity: ActivityPage,
  mail: MailPage,
  folders: FoldersPage,
  telegram: TelegramPage,
  tools: ToolsPage,
  guidelines: GuidelinesPage,
  tags: TagsPage,
  keys: KeysPage,
  settings: SettingsPage,
};

export default function App() {
  const { data: settings } = useSettings();
  const language = settings?.ui.language ?? initialLanguage();
  useApplyTheme(settings?.ui.theme ?? storedTheme());
  return (
    <I18nProvider language={language}>
      <TooltipProvider>
        <Shell />
        <Toaster />
      </TooltipProvider>
    </I18nProvider>
  );
}

function Shell() {
  useApiEvents();
  const { page } = useRoute();
  const narrow = useMediaQuery("(max-width: 1099px)");
  const [manual, setManual] = useLocalPref<"auto" | "expanded" | "collapsed">("sidebar", "auto");
  const collapsed = manual === "auto" ? narrow : manual === "collapsed";
  const { toggle: togglePause } = useServerPause();
  const { data: counts } = useActionCounts();

  // Window title carries the pending count (visible in the taskbar / dock).
  useEffect(() => {
    const n = counts?.pending ?? 0;
    document.title = n > 0 ? `(${n}) FlussoMCP` : "FlussoMCP";
  }, [counts?.pending]);

  useHotkey("mod+k", () => setUi({ paletteOpen: true }), { allowInInputs: true, allowInModals: true });
  useHotkey("?", () => setUi({ shortcutsOpen: true }));
  useHotkey("mod+shift+p", togglePause, { allowInInputs: true });
  useHotkey(
    ALL_NAV_ITEMS.map((it) => `mod+${it.digit}`),
    (e) => {
      const item = ALL_NAV_ITEMS.find((it) => String(it.digit) === e.key);
      if (item) navigate(item.page);
    },
    { allowInInputs: true },
  );

  const Page = PAGES[page];
  return (
    <div className="flex h-full min-w-[960px] overflow-hidden bg-bg">
      <Sidebar collapsed={collapsed} onToggleCollapsed={() => setManual(collapsed ? "expanded" : "collapsed")} />
      <main className="relative isolate flex min-w-0 flex-1 flex-col overflow-hidden" id="main">
        <ErrorBoundary resetKey={page}>
          <Suspense
            fallback={
              <div className="flex flex-1 items-center justify-center text-fg-muted">
                <Spinner />
              </div>
            }
          >
            <Page />
          </Suspense>
        </ErrorBoundary>
      </main>
      <CommandPalette />
      <ShortcutsOverlay />
      <UpdateDialog />
    </div>
  );
}
