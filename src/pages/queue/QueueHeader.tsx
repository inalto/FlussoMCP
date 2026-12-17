import { useState } from "react";
import { ChevronDown, Infinity as InfinityIcon, Pause, Play, Timer, TimerOff, Zap } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { useNow } from "@/lib/hooks";
import { formatCountdown } from "@/lib/format";
import { useAutoApprove, useServerPause } from "@/lib/controls";
import { useSettings } from "@/lib/api/hooks";
import type { AutoAllUntil } from "@/lib/api/types";
import {
  Button,
  ConfirmDialog,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui";

/** Remaining ms of auto-approve, or null when off, or Infinity for "forever". */
export function useAutoRemaining(until: AutoAllUntil): number | null {
  const now = useNow(1000);
  if (!until) return null;
  if (until === "forever") return Infinity;
  const ms = Date.parse(until) - now;
  return ms > 0 ? ms : null;
}

export function AutoApproveControl() {
  const { t } = useT();
  const { until, set, pending } = useAutoApprove();
  const remaining = useAutoRemaining(until);
  const active = remaining !== null;
  const [confirmForever, setConfirmForever] = useState(false);

  return (
    <>
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button
            variant={active ? "pending" : "secondary"}
            loading={pending}
            icon={active ? <Zap /> : <Timer />}
            iconRight={<ChevronDown className="opacity-60" />}
            aria-label={active ? t("auto.activeLabel") : t("auto.label")}
          >
            {active ? (
              <span className="font-display tabular">{remaining === Infinity ? t("auto.forever.short") : formatCountdown(remaining)}</span>
            ) : (
              t("auto.label")
            )}
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent className="w-72">
          <DropdownMenuLabel>{t("auto.menuTitle")}</DropdownMenuLabel>
          <p className="px-2 pb-2 text-sm text-fg-subtle">{t("auto.menuHint")}</p>
          <DropdownMenuItem icon={<Timer />} onSelect={() => set("15m")}>
            {t("auto.15m")}
          </DropdownMenuItem>
          <DropdownMenuItem icon={<Timer />} onSelect={() => set("1h")}>
            {t("auto.1h")}
          </DropdownMenuItem>
          <DropdownMenuItem icon={<InfinityIcon />} onSelect={() => setConfirmForever(true)}>
            {t("auto.forever")}
          </DropdownMenuItem>
          {active ? (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem icon={<TimerOff />} onSelect={() => set("off")}>
                {t("auto.turnOff")}
              </DropdownMenuItem>
            </>
          ) : null}
        </DropdownMenuContent>
      </DropdownMenu>
      <ConfirmDialog
        open={confirmForever}
        onOpenChange={setConfirmForever}
        title={t("auto.foreverConfirmTitle")}
        description={t("auto.foreverConfirmBody")}
        confirmLabel={t("auto.foreverConfirm")}
        destructive
        onConfirm={() => set("forever")}
      />
    </>
  );
}

export function PauseButton() {
  const { t } = useT();
  const { paused, toggle, pending } = useServerPause();
  return (
    <Button
      variant={paused ? "primary" : "secondary"}
      icon={paused ? <Play /> : <Pause />}
      onClick={toggle}
      loading={pending}
      title={paused ? t("server.resumeHint") : t("server.pauseHint")}
    >
      {paused ? t("server.resume") : t("server.pause")}
    </Button>
  );
}

/** Unmistakable amber band while auto-approve is on, with a live countdown. */
export function AutoApproveBanner() {
  const { t } = useT();
  const { data: settings } = useSettings();
  const { set, pending } = useAutoApprove();
  const remaining = useAutoRemaining(settings?.approval.auto_all_until ?? null);
  if (remaining === null) return null;
  return (
    <div
      role="status"
      className="flex items-center gap-3 border-b border-pending-border bg-pending px-6 py-2 text-[#3d2400]"
      style={{ backgroundImage: "repeating-linear-gradient(135deg, transparent 0 14px, rgb(255 255 255 / 0.12) 14px 28px)" }}
    >
      <Zap className="size-4 shrink-0" />
      <p className="min-w-0 flex-1 text-base">
        <span className="font-semibold">{t("auto.bannerTitle")}</span>{" "}
        <span className="opacity-90">{t("auto.bannerBody")}</span>
      </p>
      <span className="shrink-0 font-display text-lg font-bold tabular">
        {remaining === Infinity ? t("auto.untilOff") : t("auto.endsIn", { time: formatCountdown(remaining) })}
      </span>
      <Button size="sm" variant="secondary" className="border-black/15 bg-white/85 text-[#3d2400] hover:bg-white" loading={pending} onClick={() => set("off")}>
        {t("auto.turnOff")}
      </Button>
    </div>
  );
}

export function PausedBanner() {
  const { t } = useT();
  const { paused, setPaused, pending } = useServerPause();
  if (!paused) return null;
  return (
    <div role="status" className={cn("flex items-center gap-3 border-b border-border bg-surface-active px-6 py-2 text-fg")}>
      <Pause className="size-4 shrink-0 text-fg-muted" />
      <p className="min-w-0 flex-1 text-base">
        <span className="font-semibold">{t("server.pausedBannerTitle")}</span> <span className="text-fg-muted">{t("server.pausedBannerBody")}</span>
      </p>
      <Button size="sm" variant="primary" icon={<Play />} loading={pending} onClick={() => setPaused(false)}>
        {t("server.resume")}
      </Button>
    </div>
  );
}
