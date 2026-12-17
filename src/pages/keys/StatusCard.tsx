import { useMemo } from "react";
import { Globe, Pause, Play, RefreshCw, Server } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation, useServerInfo } from "@/lib/api/hooks";
import { useServerPause } from "@/lib/controls";
import { formatRelative } from "@/lib/format";
import { useNow } from "@/lib/hooks";
import { Button, Card, CopyButton, ErrorState, Skeleton, StatusDot, toast } from "@/components/ui";
import { messages } from "./messages";

export function StatusCard() {
  const { t, language } = useT();
  const lt = useLocalT(messages);
  const now = useNow(30_000);
  const info = useServerInfo();
  const { paused, toggle, pending } = useServerPause();
  const restart = useApiMutation("server_restart", {
    onError: (e) => toast.error(lt("server.restartFailed"), { description: errorMessage(e) }),
  });

  const status = info.data?.status;
  const view = useMemo(() => {
    if (!status) return null;
    if (status.state === "error") return { tone: "danger" as const, label: lt("server.error"), pulse: false };
    if (status.state === "stopped") return { tone: "neutral" as const, label: lt("server.stopped"), pulse: false };
    if (status.state === "starting") return { tone: "pending" as const, label: lt("server.starting"), pulse: true };
    if (paused || status.paused) return { tone: "pending" as const, label: lt("server.paused"), pulse: false };
    return { tone: "success" as const, label: lt("server.running"), pulse: true };
  }, [status, paused, lt]);

  if (info.isPending) {
    return (
      <Card className="p-5">
        <Skeleton className="h-6 w-40" />
        <Skeleton className="mt-4 h-9 w-full" />
      </Card>
    );
  }
  if (info.error || !info.data || !status || !view) {
    return (
      <Card>
        <ErrorState error={info.error ?? lt("server.loadError")} onRetry={() => void info.refetch()} />
      </Card>
    );
  }

  const data = info.data;
  const isPaused = paused || status.paused;
  const canTogglePause = status.state === "running";

  return (
    <Card
      className={cn(
        "p-5",
        view.tone === "danger" && "border-danger/40",
        isPaused && status.state === "running" && "border-pending-border",
      )}
    >
      <div className="flex items-start gap-4">
        <div className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-primary-soft text-primary">
          <Server className="size-5" />
        </div>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2.5">
            <h2 className="font-display text-lg font-bold text-fg">{lt("server.title")}</h2>
            <span
              className={cn(
                "inline-flex h-6 items-center gap-1.5 rounded-full px-2.5 text-sm font-medium",
                view.tone === "success" && "bg-success-soft text-success-fg",
                view.tone === "pending" && "bg-pending-soft text-pending-fg",
                view.tone === "danger" && "bg-danger-soft text-danger-fg",
                view.tone === "neutral" && "bg-neutral-soft text-neutral-fg",
              )}
              role="status"
            >
              <StatusDot tone={view.tone} pulse={view.pulse} />
              {view.label}
            </span>
            {status.state === "running" && status.started_at ? (
              <span className="text-sm text-fg-subtle">{lt("server.sinceHint", { when: formatRelative(status.started_at, now, language) })}</span>
            ) : null}
          </div>
          {status.state === "error" && status.error ? (
            <p className="mt-1.5 text-sm text-danger-fg selectable">
              {status.error}
              <span className="mt-0.5 block text-fg-subtle">{lt("server.errorHint")}</span>
            </p>
          ) : null}
          {isPaused && status.state === "running" ? <p className="mt-1.5 text-sm text-pending-fg">{lt("server.pausedBody")}</p> : null}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {status.state === "error" || status.state === "stopped" ? (
            <Button variant="secondary" icon={<RefreshCw />} loading={restart.isPending} onClick={() => restart.mutate({})}>
              {lt("server.restart")}
            </Button>
          ) : null}
          {canTogglePause ? (
            <Button
              variant={isPaused ? "pending" : "secondary"}
              icon={isPaused ? <Play /> : <Pause />}
              loading={pending}
              onClick={toggle}
            >
              {isPaused ? t("server.resume") : t("server.pause")}
            </Button>
          ) : null}
        </div>
      </div>

      <div className="mt-4 flex flex-col gap-2.5">
        <UrlRow label={lt("server.url")} url={data.mcp_url} icon={<Globe />} />
        {data.lan_urls.map((u) => (
          <UrlRow key={u} label={lt("server.lan")} url={u} icon={<Globe />} />
        ))}
        {data.lan_urls.length === 0 ? <p className="text-sm text-fg-subtle">{lt("server.localOnly")}</p> : null}
      </div>
    </Card>
  );
}

function UrlRow({ label, url, icon }: { label: string; url: string; icon: React.ReactNode }) {
  return (
    <div className="flex items-center gap-2.5 rounded-lg border border-border bg-surface-2 py-1 pr-1 pl-3">
      <span className="text-fg-subtle [&_svg]:size-3.5">{icon}</span>
      <span className="hidden shrink-0 text-sm text-fg-subtle sm:inline">{label}</span>
      <code className="selectable min-w-0 flex-1 truncate font-mono text-base text-fg">{url}</code>
      <CopyButton value={url} label={undefined} size="md" />
    </div>
  );
}
