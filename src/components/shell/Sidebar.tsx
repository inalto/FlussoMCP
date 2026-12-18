import { ArrowUpCircle, Monitor, Moon, PanelLeftClose, PanelLeftOpen, Pause, Play, Search, Sun } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { navigate, useRoute } from "@/lib/router";
import { useActionCounts, useServerStatus, useTelegramStatus, useUpdateStatus } from "@/lib/api/hooks";
import { isConfigured, needsAttention } from "@/lib/telegram";
import { isInstalling, offeredVersion, progressFraction, progressPercent, showsAffordance } from "@/lib/updates";
import { useServerPause, useThemeControl } from "@/lib/controls";
import { setUi } from "@/lib/ui-store";
import { isMac } from "@/lib/hooks";
import { isMock } from "@/lib/api";
import { CountBadge, IconButton, Kbd, StatusDot, Tooltip } from "@/components/ui";
import { BrandMark, Wordmark } from "./brand";
import { NAV_GROUPS, SETTINGS_ITEM, type NavItem } from "./nav";

export function Sidebar({ collapsed, onToggleCollapsed }: { collapsed: boolean; onToggleCollapsed: () => void }) {
  const { t, tn } = useT();
  const { page } = useRoute();
  const { data: counts } = useActionCounts();
  const pending = counts?.pending ?? 0;
  const { data: telegram } = useTelegramStatus();
  // Telegram: a red dot when the bot needs the user, a neutral count of the chats to review
  // (amber stays reserved for the actions waiting in the queue).
  const telegramAlert = needsAttention(telegram);
  const telegramNew = isConfigured(telegram) ? (telegram?.chats_pending ?? 0) : 0;

  const item = (it: NavItem) => {
    const active = page === it.page;
    const Icon = it.icon;
    const badge = it.page === "queue" ? pending : 0;
    const alert = it.page === "telegram" && telegramAlert;
    const extra = it.page === "telegram" && !telegramAlert ? telegramNew : 0;
    const link = (
      <a
        key={it.page}
        href={`#/${it.page}`}
        onClick={(e) => {
          e.preventDefault();
          navigate(it.page);
        }}
        aria-current={active ? "page" : undefined}
        className={cn(
          "group relative flex h-8 items-center gap-2.5 rounded-md text-base font-medium transition-colors duration-(--duration-fast)",
          collapsed ? "w-9 justify-center" : "px-2.5",
          active ? "bg-surface text-fg shadow-sm" : "text-fg-muted hover:bg-surface-hover hover:text-fg",
        )}
      >
        <Icon className={cn("size-4 shrink-0", active ? "text-primary" : "text-fg-subtle group-hover:text-fg-muted")} strokeWidth={2} />
        {collapsed ? (
          badge > 0 ? (
            <span className="absolute top-1 right-1 size-2 rounded-full bg-pending ring-2 ring-sidebar" aria-hidden />
          ) : alert ? (
            <span className="absolute top-1 right-1 size-2 rounded-full bg-danger ring-2 ring-sidebar" aria-hidden />
          ) : extra > 0 ? (
            <span className="absolute top-1 right-1 size-2 rounded-full bg-fg-subtle ring-2 ring-sidebar" aria-hidden />
          ) : null
        ) : (
          <>
            <span className="flex-1 truncate">{t(it.label)}</span>
            {badge > 0 ? (
              <CountBadge count={badge} tone="pending" />
            ) : null}
            {alert ? <span className="mr-1 size-2 shrink-0 rounded-full bg-danger" aria-hidden /> : null}
            {extra > 0 ? <CountBadge count={extra} tone="neutral" /> : null}
          </>
        )}
        {badge > 0 ? <span className="sr-only">{t("nav.pendingCount", { count: badge })}</span> : null}
        {alert ? <span className="sr-only">{t("nav.telegramAttention")}</span> : null}
        {extra > 0 ? <span className="sr-only">{tn("nav.telegramNewChats", extra)}</span> : null}
      </a>
    );
    return collapsed ? (
      <Tooltip
        key={it.page}
        content={badge > 0 ? `${t(it.label)} · ${badge}` : alert ? t("nav.telegramAttention") : extra > 0 ? `${t(it.label)} · ${tn("nav.telegramNewChats", extra)}` : t(it.label)}
        shortcut={`mod+${it.digit}`}
        side="right"
      >
        {link}
      </Tooltip>
    ) : (
      link
    );
  };

  return (
    <nav
      aria-label={t("nav.main")}
      className={cn(
        "flex h-full shrink-0 flex-col border-r border-border bg-sidebar transition-[width] duration-(--duration-slow) ease-(--ease-out-soft)",
        collapsed ? "w-[60px] items-center" : "w-[224px]",
      )}
    >
      {/* Brand */}
      <div className={cn("flex h-14 shrink-0 items-center", collapsed ? "justify-center" : "px-4")}>
        <a
          href="#/queue"
          onClick={(e) => {
            e.preventDefault();
            navigate("queue");
          }}
          className="flex items-center rounded-md"
          aria-label="FlussoMCP"
        >
          {collapsed ? <BrandMark className="size-7" /> : <Wordmark className="h-[22px]" />}
        </a>
        {isMock && !collapsed ? (
          <span className="ml-auto rounded-full border border-border px-1.5 text-2xs font-medium text-fg-subtle" title={t("app.demo")}>
            demo
          </span>
        ) : null}
      </div>

      {/* Search / palette */}
      <div className={cn("shrink-0 pb-2", collapsed ? "" : "px-3")}>
        {collapsed ? (
          <IconButton label={t("palette.open")} shortcut="mod+k" tooltipSide="right" icon={<Search />} onClick={() => setUi({ paletteOpen: true })} />
        ) : (
          <button
            type="button"
            onClick={() => setUi({ paletteOpen: true })}
            className="flex h-8 w-full items-center gap-2 rounded-md border border-border bg-surface px-2.5 text-sm text-fg-subtle shadow-xs hover:border-border-strong hover:text-fg-muted"
          >
            <Search className="size-3.5" />
            <span className="flex-1 text-left">{t("palette.searchShort")}</span>
            <Kbd>{isMac ? "⌘K" : "Ctrl K"}</Kbd>
          </button>
        )}
      </div>

      {/* Navigation */}
      <div className={cn("flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto py-2", collapsed ? "items-center" : "px-3")}>
        {NAV_GROUPS.map((g, gi) => (
          <div key={gi} className={cn("flex flex-col gap-0.5", collapsed && "items-center")}>
            {g.label ? (
              collapsed ? (
                <div className="mx-auto mb-1 h-px w-6 bg-border" />
              ) : (
                <div className="px-2.5 pb-1 text-2xs font-semibold tracking-wider text-fg-subtle uppercase">{t(g.label)}</div>
              )
            ) : null}
            {g.items.map(item)}
          </div>
        ))}
      </div>

      {/* Footer: settings, server, theme */}
      <div className={cn("flex shrink-0 flex-col gap-2 border-t border-border py-3", collapsed ? "items-center" : "px-3")}>
        {item(SETTINGS_ITEM)}
        <UpdateAffordance collapsed={collapsed} />
        <ServerControl collapsed={collapsed} />
        <div className={cn("flex items-center gap-1", collapsed ? "flex-col" : "justify-between pt-0.5")}>
          <ThemeButton collapsed={collapsed} />
          <IconButton
            size="sm"
            label={collapsed ? t("nav.expand") : t("nav.collapse")}
            tooltipSide={collapsed ? "right" : "top"}
            icon={collapsed ? <PanelLeftOpen /> : <PanelLeftClose />}
            onClick={onToggleCollapsed}
          />
        </div>
      </div>
    </nav>
  );
}

function ThemeButton({ collapsed }: { collapsed: boolean }) {
  const { t } = useT();
  const { theme, cycle } = useThemeControl();
  const icon = theme === "light" ? <Sun /> : theme === "dark" ? <Moon /> : <Monitor />;
  const label = `${t("theme.label")}: ${t(`theme.${theme}`)}`;
  return <IconButton size="sm" label={label} tooltipSide={collapsed ? "right" : "top"} icon={icon} onClick={cycle} />;
}

function ServerControl({ collapsed }: { collapsed: boolean }) {
  const { t } = useT();
  const { data: status, isLoading } = useServerStatus();
  const { paused, toggle, pending } = useServerPause();

  const state = status?.state ?? "starting";
  const tone = state === "error" ? "danger" : paused ? "pending" : state === "running" ? "success" : "neutral";
  const label =
    state === "error"
      ? t("server.error")
      : paused
        ? t("server.paused")
        : state === "running"
          ? t("server.running")
          : state === "stopped"
            ? t("server.stopped")
            : t("server.starting");
  const detail = state === "error" ? (status?.error ?? "") : status ? `${status.host}:${status.port}` : "";
  const pauseLabel = paused ? t("server.resume") : t("server.pause");

  if (collapsed) {
    return (
      <Tooltip content={`${label}${detail ? ` · ${detail}` : ""} — ${pauseLabel}`} side="right">
        <button
          type="button"
          onClick={toggle}
          disabled={pending || isLoading}
          aria-label={`${label}. ${pauseLabel}`}
          className="flex size-9 items-center justify-center rounded-md hover:bg-surface-hover"
        >
          <StatusDot tone={tone} pulse={state === "running" && !paused} />
        </button>
      </Tooltip>
    );
  }

  return (
    <div
      className={cn(
        "flex items-center gap-2 rounded-lg border px-2.5 py-2",
        paused ? "border-pending-border bg-pending-soft" : state === "error" ? "border-danger/40 bg-danger-soft" : "border-border bg-surface",
      )}
    >
      <StatusDot tone={tone} pulse={state === "running" && !paused} />
      <div className="min-w-0 flex-1 leading-tight">
        <div className={cn("truncate text-sm font-medium", paused ? "text-pending-fg" : state === "error" ? "text-danger-fg" : "text-fg")}>{label}</div>
        {detail ? <div className="truncate font-mono text-2xs text-fg-subtle" title={detail}>{detail}</div> : null}
      </div>
      <IconButton
        size="xs"
        variant={paused ? "pending" : "ghost"}
        label={pauseLabel}
        icon={paused ? <Play /> : <Pause />}
        onClick={toggle}
        loading={pending}
        disabled={state === "error" || state === "stopped"}
      />
    </div>
  );
}

/** "Aggiornamento disponibile · vX.Y.Z": quiet but always visible while a release waits. */
function UpdateAffordance({ collapsed }: { collapsed: boolean }) {
  const { t } = useT();
  const { data: status } = useUpdateStatus();
  if (!showsAffordance(status)) return null;
  const version = offeredVersion(status) ?? "";
  const busy = isInstalling(status);
  const fraction = status?.state === "downloading" ? progressFraction(status.downloaded, status.total) : busy ? 1 : null;
  const percent = status?.state === "downloading" ? progressPercent(status.downloaded, status.total) : null;
  const title = busy ? t("update.downloadingShort", { percent: percent ?? "…" }) : t("update.available");
  const open = () => setUi({ updateOpen: true });

  if (collapsed) {
    return (
      <Tooltip content={busy ? title : t("update.availableShort", { version })} side="right">
        <button
          type="button"
          onClick={open}
          aria-label={t("update.availableAria", { version })}
          className="relative flex size-9 items-center justify-center rounded-md text-primary hover:bg-primary-soft"
        >
          <ArrowUpCircle className="size-[18px]" />
          <span className="absolute top-1.5 right-1.5 size-2 rounded-full bg-primary ring-2 ring-sidebar" aria-hidden />
        </button>
      </Tooltip>
    );
  }

  return (
    <button
      type="button"
      onClick={open}
      aria-label={t("update.availableAria", { version })}
      className={cn(
        "group flex w-full animate-fade-in items-center gap-2 rounded-lg border border-primary/30 bg-primary-soft py-2 pr-1.5 pl-2.5 text-left",
        "transition-colors duration-(--duration-fast) hover:border-primary/55",
        "focus-visible:ring-3 focus-visible:ring-primary/30 focus-visible:outline-none",
      )}
    >
      <ArrowUpCircle className="size-4 shrink-0 text-primary" />
      <span className="min-w-0 flex-1 leading-tight">
        <span className="block truncate text-sm font-medium text-primary-soft-fg">{title}</span>
        {busy ? (
          <span className="mt-1 block h-1 overflow-hidden rounded-full bg-primary/15">
            <span
              className={cn("block h-full rounded-full bg-primary transition-[width] duration-200", fraction === null && "w-1/3 animate-shimmer")}
              style={fraction === null ? undefined : { width: `${fraction * 100}%` }}
            />
          </span>
        ) : (
          <span className="block truncate font-mono text-2xs text-primary-soft-fg/75">v{version}</span>
        )}
      </span>
    </button>
  );
}
