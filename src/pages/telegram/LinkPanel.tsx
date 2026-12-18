import { useEffect, useRef, useState } from "react";
import { CheckCircle2, Clock, ExternalLink, Power, RefreshCw, Send, ShieldAlert, TriangleAlert, UserMinus } from "lucide-react";
import { errorMessage, listen } from "@/lib/api";
import { useApiMutation, useUpdateSettings } from "@/lib/api/hooks";
import type { TelegramApprover, TelegramStatus } from "@/lib/api/types";
import { openExternal } from "@/lib/clipboard";
import { useNow } from "@/lib/hooks";
import { MAX_APPROVERS, formatLinkCode, formatMinSec, secondsUntil, startCommand } from "@/lib/telegram";
import { Button, CopyButton, Spinner, toast } from "@/components/ui";
import { ChatAvatar, QrCode, testToast, useTelegramT } from "./parts";

export interface LinkPanelProps {
  status: TelegramStatus;
  /** Ask for a code as soon as the panel shows (the user already said "link"). */
  autoStart?: boolean;
  /** Told when somebody linked (or the link was removed again with "Non sei tu?"). */
  onLinkedChange?: (approver: TelegramApprover | null) => void;
}

/**
 * Linking of an approver: one-time code as QR, deep link and typed command, with the live
 * confirmation of who linked. Used by step 3 of the setup and by "Aggiungi approvatore".
 * The owner cancels a code left unused when it closes (`telegram_link_cancel`).
 */
export function LinkPanel({ status, autoStart, onLinkedChange }: LinkPanelProps) {
  const { lt, ltn } = useTelegramT();
  const now = useNow(1000);
  const update = useUpdateSettings();
  const start = useApiMutation("telegram_link_start");
  const cancel = useApiMutation("telegram_link_cancel");
  const revoke = useApiMutation("telegram_approver_revoke");
  const test = useApiMutation("telegram_test");
  const [linked, setLinked] = useState<TelegramApprover | null>(null);
  const [startError, setStartError] = useState<string | null>(null);
  const asked = useRef(false);
  const onLinkedRef = useRef(onLinkedChange);
  onLinkedRef.current = onLinkedChange;

  const link = status.link;
  const online = status.connection.state === "online";
  const full = status.approvers >= MAX_APPROVERS;

  // Only a link completed while a code of this panel was out counts as "ours".
  const waitingRef = useRef(false);
  waitingRef.current = !!link || start.isPending;
  useEffect(
    () =>
      listen("telegram-linked", (approver) => {
        if (!waitingRef.current && !asked.current) return;
        setLinked(approver);
        onLinkedRef.current?.(approver);
      }),
    [],
  );

  const request = () => {
    setStartError(null);
    asked.current = true;
    start.mutate({}, { onError: (e) => setStartError(errorMessage(e)) });
  };

  // Auto start once, when the bot is ready and no code is out yet.
  const autoDone = useRef(false);
  useEffect(() => {
    if (!autoStart || autoDone.current || linked) return;
    if (!online || full) return;
    autoDone.current = true;
    // A failure left over from an earlier attempt is history: opening the panel asks again.
    if (!link) request();
    else asked.current = true;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [autoStart, online, full, link, linked]);

  // Keyboard users land on the thing to press as soon as the code is there (the dialog opened,
  // or the step changed, while the code was still being created).
  const openRef = useRef<HTMLButtonElement>(null);
  const code = link?.code ?? null;
  useEffect(() => {
    if (!code || !autoStart) return;
    const active = document.activeElement;
    if (!active || active === document.body || active.getAttribute("role") === "dialog") openRef.current?.focus();
  }, [code, autoStart]);

  const liveRegion = "flex flex-col items-center gap-3 px-2 py-4 text-center";

  if (linked) {
    return (
      <div className={liveRegion} role="status" aria-live="polite">
        <span className="flex size-12 items-center justify-center rounded-full bg-success-soft text-success-fg">
          <CheckCircle2 className="size-6" />
        </span>
        <div>
          <p className="font-display text-lg font-bold text-fg">{lt("link.linked", { name: linked.username ? `${linked.name} (@${linked.username})` : linked.name })}</p>
          <p className="mt-0.5 text-sm text-fg-subtle">{lt("link.linkedBody")}</p>
        </div>
        <div className="flex flex-wrap items-center justify-center gap-2">
          <Button
            icon={<Send />}
            loading={test.isPending}
            onClick={() =>
              test.mutate({}, {
                onSuccess: (r) => testToast(r, lt),
                onError: (e) => toast.error(lt("bot.testFail"), { description: errorMessage(e) }),
              })
            }
          >
            {lt("link.test")}
          </Button>
          <Button
            variant="ghost"
            icon={<UserMinus />}
            loading={revoke.isPending}
            onClick={() =>
              revoke.mutate(
                { id: linked.id },
                {
                  onSuccess: () => {
                    toast.info(lt("appr.remove.done", { name: linked.name }));
                    asked.current = false;
                    setLinked(null);
                    onLinkedRef.current?.(null);
                  },
                  onError: (e) => toast.error(lt("appr.remove.failed"), { description: errorMessage(e) }),
                },
              )
            }
          >
            {lt("link.notYou")}
          </Button>
        </div>
      </div>
    );
  }

  // The code was dropped because somebody else used the bot: said before anything else, also
  // while the bot is still not back online.
  if (status.link_failure === "interrupted" && !start.isPending) {
    return (
      <div className={liveRegion} role="alert">
        <span className="flex size-12 items-center justify-center rounded-full bg-danger-soft text-danger-fg">
          <ShieldAlert className="size-6" />
        </span>
        <div>
          <p className="font-display text-md font-bold text-fg">{lt("link.interrupted")}</p>
          <p className="mx-auto mt-0.5 max-w-md text-sm text-fg-subtle">{lt("link.interruptedBody")}</p>
        </div>
        {startError ? (
          <p role="alert" className="rounded-md bg-danger-soft px-3 py-2 text-sm text-danger-fg">
            {lt("link.failed")}: {startError}
          </p>
        ) : null}
        {online && !full ? (
          <Button data-autofocus icon={<RefreshCw />} onClick={request}>
            {lt("link.newCode")}
          </Button>
        ) : null}
      </div>
    );
  }

  // Not online: say which of the many reasons it is, with the way out when there is one here.
  if (!online) {
    const state = status.connection.state;
    if (state === "disabled") {
      const turnOn = () => update.mutate({ patch: { telegram_enabled: true } }, { onError: (e) => toast.error(lt("saveFailed"), { description: errorMessage(e) }) });
      return (
        <div className={liveRegion} role="status">
          <span className="flex size-12 items-center justify-center rounded-full bg-neutral-soft text-neutral-fg">
            <Power className="size-6" />
          </span>
          <div>
            <p className="font-display text-md font-bold text-fg">{lt("link.off.title")}</p>
            <p className="mx-auto mt-0.5 max-w-sm text-sm text-fg-subtle">{status.needs_review ? lt("link.review.body") : lt("link.off.body")}</p>
          </div>
          <Button data-autofocus variant="primary" icon={<Power />} loading={update.isPending} onClick={turnOn}>
            {status.needs_review ? lt("banner.review.action") : lt("link.off.action")}
          </Button>
        </div>
      );
    }
    if (state === "connecting") {
      return (
        <p className="flex items-center justify-center gap-2 py-8 text-base text-fg-muted" role="status">
          <Spinner className="size-4" />
          {lt("link.connecting")}
        </p>
      );
    }
    const reason = state === "offline" ? "link.offline" : state === "unauthorized" ? "link.unauthorized" : state === "conflict" ? "link.conflict" : state === "stopped" ? "link.stopped" : "link.notOnline";
    return <PanelNote tone={state === "unauthorized" || state === "conflict" ? "danger" : "pending"} title={lt(reason)} />;
  }
  if (full) return <PanelNote tone="neutral" title={lt("link.full")} />;

  const seconds = link ? (secondsUntil(link.expires_at, now) ?? 0) : 0;
  // While a new code is being asked for, the end of the previous one is no longer the news.
  const failure = start.isPending ? null : (status.link_failure ?? (link && seconds === 0 ? "expired" : null));

  if (failure) {
    return (
      <div className={liveRegion} role="alert">
        <span className="flex size-12 items-center justify-center rounded-full bg-pending-soft text-pending-fg">{failure === "expired" ? <Clock className="size-6" /> : <TriangleAlert className="size-6" />}</span>
        <div>
          <p className="font-display text-md font-bold text-fg">{failure === "expired" ? lt("link.expired") : lt("link.attempts")}</p>
          <p className="mx-auto mt-0.5 max-w-sm text-sm text-fg-subtle">{failure === "expired" ? lt("link.expiredBody") : lt("link.attemptsBody")}</p>
        </div>
        <Button data-autofocus variant="primary" icon={<RefreshCw />} loading={start.isPending} onClick={request}>
          {lt("link.newCode")}
        </Button>
      </div>
    );
  }

  if (!link) {
    return (
      <div className={liveRegion}>
        {start.isPending ? (
          <p className="flex items-center gap-2 py-6 text-base text-fg-muted" role="status">
            <Spinner className="size-4" />
            {lt("link.starting")}
          </p>
        ) : (
          <>
            {startError ? (
              <p role="alert" className="rounded-md bg-danger-soft px-3 py-2 text-sm text-danger-fg">
                {lt("link.failed")}: {startError}
              </p>
            ) : null}
            <Button data-autofocus variant="primary" onClick={request}>
              {lt("link.start")}
            </Button>
          </>
        )}
      </div>
    );
  }

  const username = status.bot?.username ?? "";
  const command = startCommand(link.code);
  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-col items-center gap-5 sm:flex-row sm:items-start">
        <div className="flex shrink-0 flex-col items-center gap-2">
          <QrCode value={link.url} label={lt("link.qrAlt", { username })} size={176} />
          <p className="text-center text-sm font-medium text-fg">{lt("link.scan")}</p>
          <p className="-mt-1.5 max-w-[176px] text-center text-xs text-fg-subtle">{lt("link.scanBody")}</p>
        </div>
        <div className="flex min-w-0 flex-1 flex-col gap-3 self-stretch">
          <div>
            <Button ref={openRef} data-autofocus variant="primary" icon={<ExternalLink />} onClick={() => void openExternal(link.url)}>
              {lt("link.open")}
            </Button>
            <p className="mt-1 text-xs text-fg-subtle">{lt("link.openHint")}</p>
          </div>
          <div className="rounded-lg border border-border bg-surface-2 p-3">
            <p className="text-sm text-fg-muted">{lt("link.manual", { username })}</p>
            <div className="mt-1.5 flex items-center gap-2">
              <code className="selectable min-w-0 flex-1 truncate rounded-md border border-border bg-surface px-2.5 py-1.5 font-mono text-base text-fg" aria-label={command}>
                /start <span className="font-bold tracking-wider">{formatLinkCode(link.code)}</span>
              </code>
              <CopyButton value={command} label={lt("link.copyCommand")} variant="secondary" />
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
            <span className="inline-flex items-center gap-1.5 text-fg-muted">
              <Clock className="size-3.5" />
              <span className="tabular">{lt("link.expiresIn", { time: formatMinSec(seconds) })}</span>
            </span>
            <Button
              variant="link"
              size="sm"
              onClick={() => {
                asked.current = false;
                cancel.mutate({});
              }}
            >
              {lt("link.cancel")}
            </Button>
          </div>
        </div>
      </div>
      <p className="flex items-center justify-center gap-2 rounded-lg bg-telegram-soft px-3 py-2.5 text-base text-telegram-fg" role="status" aria-live="polite">
        <Spinner className="size-4" />
        {lt("link.waiting")}
      </p>
      {/* The bot never answers a wrong code: the only feedback for a typing mistake is here. */}
      {link.wrong_attempts > 0 ? (
        <p role="alert" className="flex items-start gap-2 rounded-lg bg-pending-soft px-3 py-2.5 text-sm text-pending-fg">
          <TriangleAlert className="mt-0.5 size-3.5 shrink-0" aria-hidden />
          {ltn("link.wrong", link.wrong_attempts)}
        </p>
      ) : null}
    </div>
  );
}

const NOTE_TONE = { pending: "bg-pending-soft text-pending-fg", neutral: "bg-neutral-soft text-neutral-fg", danger: "bg-danger-soft text-danger-fg" } as const;

function PanelNote({ title, tone }: { title: string; tone: keyof typeof NOTE_TONE }) {
  return (
    <p role="status" className={`rounded-lg px-3 py-3 text-center text-base ${NOTE_TONE[tone]}`}>
      {title}
    </p>
  );
}

/** Small avatar + name row, used where an approver is named. */
export function ApproverName({ approver }: { approver: TelegramApprover }) {
  return (
    <span className="inline-flex min-w-0 items-center gap-2">
      <ChatAvatar name={approver.name} size="sm" />
      <span className="truncate">{approver.name}</span>
    </span>
  );
}
