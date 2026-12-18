import { useEffect, useRef, useState } from "react";
import { ArrowUpCircle, Bell, DatabaseBackup, FileJson, Info, MonitorCog, Palette, Server, ShieldCheck, type LucideIcon } from "lucide-react";
import { cn } from "@/lib/cn";
import { useLocalT } from "@/i18n";
import { useSettings } from "@/lib/api/hooks";
import { ErrorState, PageHeader, Skeleton } from "@/components/ui";
import { settingsMessages, type SettingsKey } from "./messages";
import { AboutSection } from "./AboutSection";
import { BackupSection } from "./BackupSection";
import { ConfigSection } from "./ConfigSection";
import { ServerSection } from "./ServerSection";
import { UpdatesSection } from "./UpdatesSection";
import { AppearanceSection, ApprovalSection, BehaviorSection, NotificationsSection } from "./PreferenceSections";

const SECTIONS: { id: string; label: SettingsKey; icon: LucideIcon }[] = [
  { id: "server", label: "secServer", icon: Server },
  { id: "approval", label: "secApproval", icon: ShieldCheck },
  { id: "appearance", label: "secAppearance", icon: Palette },
  { id: "notifications", label: "secNotifications", icon: Bell },
  { id: "behavior", label: "secBehavior", icon: MonitorCog },
  { id: "updates", label: "secUpdates", icon: ArrowUpCircle },
  { id: "config", label: "secConfig", icon: FileJson },
  { id: "backup", label: "secBackup", icon: DatabaseBackup },
  { id: "about", label: "secAbout", icon: Info },
];

export default function SettingsPage() {
  const lt = useLocalT(settingsMessages);
  const settings = useSettings();
  const scrollRef = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState("server");

  // Highlight in the side navigation the last section whose top has reached the top of the scroll area.
  useEffect(() => {
    const root = scrollRef.current;
    if (!root || !settings.data) return;
    const update = () => {
      const top = root.getBoundingClientRect().top;
      let current = SECTIONS[0].id;
      for (const s of SECTIONS) {
        const el = document.getElementById(`sec-${s.id}`);
        if (el && el.getBoundingClientRect().top - top <= 130) current = s.id;
      }
      if (root.scrollTop + root.clientHeight >= root.scrollHeight - 4) current = SECTIONS[SECTIONS.length - 1].id;
      setActive(current);
    };
    update();
    root.addEventListener("scroll", update, { passive: true });
    return () => root.removeEventListener("scroll", update);
  }, [settings.data]);

  const go = (id: string) => {
    const root = scrollRef.current;
    const el = document.getElementById(`sec-${id}`);
    if (!root || !el) return;
    setActive(id);
    // Scroll only the page body (scrollIntoView would also move the app shell).
    const top = el.getBoundingClientRect().top - root.getBoundingClientRect().top + root.scrollTop - 24;
    root.scrollTo({ top, behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" });
  };

  return (
    <div className="flex h-full flex-col">
      <PageHeader title={lt("title")} description={lt("description")} />
      {settings.isError ? (
        <ErrorState error={settings.error} onRetry={() => void settings.refetch()} />
      ) : (
        <div className="flex min-h-0 flex-1">
          <nav aria-label={lt("navLabel")} className="hidden w-[196px] shrink-0 overflow-y-auto border-r border-border px-3 py-5 min-[860px]:block">
            <ul className="flex flex-col gap-0.5">
              {SECTIONS.map(({ id, label, icon: Icon }) => (
                <li key={id}>
                  <button
                    type="button"
                    onClick={() => go(id)}
                    aria-current={active === id ? "true" : undefined}
                    className={cn(
                      "flex w-full items-center gap-2.5 rounded-md px-2.5 py-1.5 text-left text-base transition-colors duration-(--duration-fast)",
                      "focus-visible:ring-3 focus-visible:ring-primary/30 focus-visible:outline-none",
                      active === id ? "bg-primary-soft font-medium text-primary-soft-fg" : "text-fg-muted hover:bg-surface-hover hover:text-fg",
                    )}
                  >
                    <Icon className="size-4 shrink-0" />
                    {lt(label)}
                  </button>
                </li>
              ))}
            </ul>
          </nav>
          <div ref={scrollRef} className="relative min-w-0 flex-1 overflow-y-auto">
            {settings.isLoading ? (
              <div className="mx-auto flex max-w-[760px] flex-col gap-4 px-6 py-6" aria-hidden>
                <Skeleton className="h-6 w-40" />
                <Skeleton className="h-40" />
                <Skeleton className="h-6 w-40" />
                <Skeleton className="h-32" />
              </div>
            ) : (
              <div className="mx-auto flex max-w-[760px] flex-col gap-9 px-6 pt-6 pb-24">
                <ServerSection />
                <ApprovalSection />
                <AppearanceSection />
                <NotificationsSection />
                <BehaviorSection />
                <UpdatesSection />
                <ConfigSection />
                <BackupSection />
                <AboutSection />
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
