import { useEffect, useState, type ReactNode } from "react";
import { CircleAlert, Lock, MessagesSquare, PowerOff, Send, ShieldCheck, Smartphone, TriangleAlert, UserPlus, WifiOff } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useTelegramStatus, useUpdateSettings } from "@/lib/api/hooks";
import type { TelegramStatus } from "@/lib/api/types";
import { useNow } from "@/lib/hooks";
import { navigate, useRoute } from "@/lib/router";
import { bannerOf, isConfigured, secondsUntil, type BannerKind } from "@/lib/telegram";
import { Button, Card, EmptyState, ErrorState, PageHeader, Skeleton, Spinner, Tabs, toast } from "@/components/ui";
import { ApprovalsTab } from "./ApprovalsTab";
import { BotTab } from "./BotTab";
import { ChatsTab } from "./ChatsTab";
import { SetupWizard, type WizardMode } from "./SetupWizard";
import { ConnectionPill, useTelegramT } from "./parts";

type Tab = "approvals" | "chats" | "bot";
const TABS: Tab[] = ["approvals", "chats", "bot"];

export default function TelegramPage() {
  const { t } = useT();
  const { lt } = useTelegramT();
  const route = useRoute();
  const query = useTelegramStatus();
  const status = query.data;
  const configured = isConfigured(status);
  const [wizard, setWizard] = useState<WizardMode | null>(null);

  const param = route.params.get("tab");
  const tab: Tab = TABS.includes(param as Tab) ? (param as Tab) : "approvals";
  const setTab = (next: Tab) => navigate("telegram", next === "approvals" ? undefined : { tab: next });

  // Deep links from the command palette and other pages: `?setup=1`, `?link=1`.
  const wantsSetup = route.params.has("setup");
  const wantsLink = route.params.has("link");
  useEffect(() => {
    if (!status || (!wantsSetup && !wantsLink)) return;
    setWizard(!isConfigured(status) ? "setup" : wantsLink ? "link" : null);
    navigate("telegram");
  }, [status, wantsSetup, wantsLink]);

  return (
    <div className="flex h-full flex-col">
      <PageHeader title={t("nav.telegram")} description={lt("subtitle")} actions={status && configured ? <ConnectionPill connection={status.connection} /> : undefined}>
        {status && configured ? (
          <Tabs<Tab>
            aria-label={lt("tabsLabel")}
            value={tab}
            onValueChange={setTab}
            className="border-b-0"
            items={[
              { value: "approvals", label: lt("tab.approvals"), icon: <ShieldCheck /> },
              { value: "chats", label: lt("tab.chats"), icon: <MessagesSquare />, count: status.chats_pending > 0 ? status.chats_pending : undefined },
              { value: "bot", label: lt("tab.bot"), icon: <Send /> },
            ]}
          />
        ) : null}
      </PageHeader>

      {status && configured ? <StatusBanner status={status} onToken={() => setWizard("token")} onLink={() => setWizard("link")} onBotTab={() => setTab("bot")} /> : null}

      {/* Keyed by tab: each section starts from its top, not where the previous one was left. */}
      <div key={configured ? tab : "setup"} className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-4xl px-6 py-5">
          {query.isLoading ? (
            <div className="flex flex-col gap-3">
              <Skeleton className="h-16 w-full rounded-xl" />
              <Skeleton className="h-40 w-full rounded-xl" />
            </div>
          ) : query.isError || !status ? (
            <ErrorState error={query.error ?? ""} onRetry={() => void query.refetch()} />
          ) : !configured ? (
            <NoBot onSetup={() => setWizard("setup")} />
          ) : tab === "approvals" ? (
            <ApprovalsTab status={status} onAddApprover={() => setWizard("link")} />
          ) : tab === "chats" ? (
            <ChatsTab status={status} />
          ) : (
            <BotTab status={status} onReplaceToken={() => setWizard("token")} />
          )}
        </div>
      </div>

      {status ? <SetupWizard mode={wizard} onClose={() => setWizard(null)} status={status} /> : null}
    </div>
  );
}

function NoBot({ onSetup }: { onSetup: () => void }) {
  const { lt } = useTelegramT();
  const features: { icon: ReactNode; title: string; body: string }[] = [
    { icon: <Smartphone />, title: lt("empty.f1.title"), body: lt("empty.f1.body") },
    { icon: <ShieldCheck />, title: lt("empty.f2.title"), body: lt("empty.f2.body") },
    { icon: <Lock />, title: lt("empty.f3.title"), body: lt("empty.f3.body") },
  ];
  return (
    <div className="flex flex-col items-center">
      <EmptyState
        icon={<Send />}
        title={lt("empty.title")}
        description={lt("empty.body")}
        actions={
          <Button variant="primary" size="lg" icon={<Send />} onClick={onSetup}>
            {lt("empty.action")}
          </Button>
        }
      >
        <p className="mt-3 text-sm text-fg-subtle">{lt("empty.time")}</p>
      </EmptyState>
      <ul className="grid w-full max-w-3xl gap-3 sm:grid-cols-3">
        {features.map((f) => (
          <li key={f.title}>
            <Card className="flex h-full flex-col gap-1.5 p-4">
              <span className="mb-1 flex size-8 items-center justify-center rounded-lg bg-telegram-soft text-telegram-fg [&_svg]:size-4">{f.icon}</span>
              <p className="text-base font-medium text-fg">{f.title}</p>
              <p className="text-sm text-fg-subtle">{f.body}</p>
            </Card>
          </li>
        ))}
      </ul>
    </div>
  );
}

type BannerTone = "danger" | "pending" | "neutral";
const BANNER_TONE: Record<BannerKind, BannerTone> = {
  unauthorized: "danger",
  other_consumer: "danger",
  webhook: "danger",
  review: "pending",
  offline: "pending",
  no_approvers: "pending",
  disabled: "neutral",
  stopped: "neutral",
};
const BANNER_CLASS: Record<BannerTone, string> = {
  danger: "border-danger/30 bg-danger-soft text-danger-fg",
  pending: "border-pending-border bg-pending-soft text-pending-fg",
  neutral: "border-border bg-surface-2 text-fg-muted",
};

/** The one message about the state of the bot, in plain words, with the way out. */
function StatusBanner({ status, onToken, onLink, onBotTab }: { status: TelegramStatus; onToken: () => void; onLink: () => void; onBotTab: () => void }) {
  const { lt, ltn } = useTelegramT();
  const update = useUpdateSettings();
  const kind = bannerOf(status);
  const now = useNow(1000);
  if (!kind) return null;
  const tone = BANNER_TONE[kind];

  const turnOn = () =>
    update.mutate(
      { patch: { telegram_enabled: true } },
      { onSuccess: () => toast.info(lt("turnedOn")), onError: (e) => toast.error(lt("saveFailed"), { description: errorMessage(e) }) },
    );

  const body = lt(`banner.${kind}.body`);
  // The countdown changes every second: it stays out of the live region (`aria-hidden`), or a
  // screen reader would read the whole banner again at every tick.
  let countdown: string | null = null;
  if (kind === "offline" && status.connection.state === "offline") {
    const seconds = secondsUntil(status.connection.retry_at, now);
    countdown = seconds && seconds > 0 ? ltn("banner.offline.retryIn", seconds) : lt("banner.offline.retrying");
  }

  const action: { label: string; run: () => void; loading?: boolean } | null =
    kind === "unauthorized" || kind === "other_consumer"
      ? { label: lt(`banner.${kind}.action`), run: onToken }
      : kind === "webhook"
        ? { label: lt("banner.webhook.action"), run: onBotTab }
        : kind === "disabled" || kind === "review"
          ? { label: lt(`banner.${kind}.action`), run: turnOn, loading: update.isPending }
          : kind === "no_approvers"
            ? { label: lt("banner.no_approvers.action"), run: onLink }
            : null;

  const Icon = kind === "offline" ? WifiOff : kind === "disabled" || kind === "stopped" ? PowerOff : kind === "no_approvers" ? UserPlus : tone === "danger" ? CircleAlert : TriangleAlert;

  return (
    <div role={tone === "danger" ? "alert" : "status"} className={cn("flex shrink-0 flex-wrap items-center gap-x-4 gap-y-2 border-b px-6 py-2.5", BANNER_CLASS[tone])}>
      <Icon className="size-4 shrink-0" aria-hidden />
      <div className="min-w-[240px] flex-1">
        <p className="text-base font-medium">{lt(`banner.${kind}.title`)}</p>
        <p className="flex items-center gap-1.5 text-sm">
          {kind === "offline" ? <Spinner className="size-3 shrink-0" /> : null}
          <span>{body}</span>
        </p>
        {countdown ? (
          <p aria-hidden className="text-sm tabular opacity-80">
            {countdown}
          </p>
        ) : null}
      </div>
      {action ? (
        <Button size="sm" variant={tone === "neutral" ? "primary" : "secondary"} loading={action.loading} onClick={action.run}>
          {action.label}
        </Button>
      ) : null}
    </div>
  );
}
