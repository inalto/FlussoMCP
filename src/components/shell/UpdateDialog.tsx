import { useEffect, useRef, type ReactNode } from "react";
import { AlertCircle, ArrowRight, ArrowUpCircle, CircleCheck, ExternalLink, Info, RotateCw, ShieldCheck } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { listen } from "@/lib/api";
import { useActionCounts } from "@/lib/api/hooks";
import type { UpdateStatus } from "@/lib/api/types";
import { useUpdater } from "@/lib/controls";
import { formatBytes, formatDate } from "@/lib/format";
import { isModalOpen } from "@/lib/hooks";
import { openExternal } from "@/lib/clipboard";
import { setUi, useUi } from "@/lib/ui-store";
import { isInstalling, offeredVersion, parseReleaseNotes, progressFraction, progressPercent, shouldAutoOpen, userIsBusy, type InlinePart } from "@/lib/updates";
import { Button, Dialog, Spinner } from "@/components/ui";

/** Versions whose dialog already opened in this run ("Più tardi" does not bring it back). */
const openedVersions = new Set<string>();

/** Last key press anywhere in the window: the dialog does not pop up mid-typing. */
let lastKeyAt = 0;
if (typeof window !== "undefined") {
  window.addEventListener("keydown", () => (lastKeyAt = Date.now()), { capture: true, passive: true });
}

/**
 * The update dialog, mounted once in the shell. It opens from the sidebar affordance, the tray
 * entry ("update-open"), the palette and Settings, and by itself once per announced version
 * when no other dialog is open.
 */
export function UpdateDialog() {
  const { t, language } = useT();
  const open = useUi("updateOpen");
  const paletteOpen = useUi("paletteOpen");
  const shortcutsOpen = useUi("shortcutsOpen");
  const { status, install, installing, skip, skipping, later, check, checking } = useUpdater();
  const { data: counts } = useActionCounts();

  // Tray entry / notification: bring the dialog up.
  useEffect(() => listen("update-open", () => setUi({ updateOpen: true })), []);

  // Remember the version shown, however the dialog was opened.
  const version = offeredVersion(status);
  useEffect(() => {
    if (open && version) openedVersions.add(version);
  }, [open, version]);

  // Open by itself once per announced version, waiting for other dialogs to close and for the
  // user to stop typing (it would take the focus and the next key press).
  const timer = useRef<number | null>(null);
  useEffect(() => {
    const tryOpen = () => {
      timer.current = null;
      if (open) return;
      const busy = isModalOpen() || paletteOpen || shortcutsOpen || userIsBusy(document.activeElement as HTMLElement | null, lastKeyAt, Date.now());
      if (shouldAutoOpen(status, openedVersions, busy)) {
        openedVersions.add(offeredVersion(status) as string);
        setUi({ updateOpen: true });
      } else if (busy && shouldAutoOpen(status, openedVersions, false)) {
        timer.current = window.setTimeout(tryOpen, 1500);
      }
    };
    tryOpen();
    return () => {
      if (timer.current) window.clearTimeout(timer.current);
    };
  }, [status, open, paletteOpen, shortcutsOpen]);

  // A skipped / finished update leaves nothing to show.
  useEffect(() => {
    if (open && status && (status.state === "idle" || status.state === "checking")) setUi({ updateOpen: false });
  }, [open, status]);

  if (!status) return null;
  const busy = isInstalling(status);
  const pending = counts?.pending ?? 0;
  const running = (counts?.executing ?? 0) + (counts?.approved ?? 0);
  const close = (v: boolean) => {
    if (v || busy) return;
    if (status.state === "available" || status.state === "unsupported") later();
    else setUi({ updateOpen: false });
  };

  let title: string;
  let icon: ReactNode = <ArrowUpCircle className="text-primary" />;
  let body: ReactNode;
  let footer: ReactNode = null;
  let footerStart: ReactNode = null;

  switch (status.state) {
    case "available":
      title = t("update.title", { version: status.version });
      body = (
        <div className="flex flex-col gap-4">
          <VersionCompare current={status.current_version} next={status.version} date={status.pub_date ? t("update.releasedOn", { date: formatDate(status.pub_date, language) }) : null} />
          <WhatHappens pending={pending} running={running} />
          <ReleaseNotes notes={status.notes} />
        </div>
      );
      footerStart = (
        <Button variant="ghost" size="sm" loading={skipping} onClick={() => void skip(status.version)}>
          {t("update.skip")}
        </Button>
      );
      footer = (
        <>
          <Button variant="secondary" onClick={later}>
            {t("update.later")}
          </Button>
          <Button variant="primary" icon={<RotateCw />} loading={installing} disabled={running > 0} onClick={install}>
            {t("update.installNow")}
          </Button>
        </>
      );
      break;
    case "unsupported":
      title = t("update.titleUnsupported", { version: status.version });
      body = (
        <div className="flex flex-col gap-4">
          <VersionCompare current={status.current_version} next={status.version} date={status.pub_date ? t("update.releasedOn", { date: formatDate(status.pub_date, language) }) : null} />
          <Callout tone="info" icon={<Info />} title={t("update.unsupportedHint")}>
            {status.reason}
          </Callout>
          <ReleaseNotes notes={status.notes} />
        </div>
      );
      footerStart = (
        <Button variant="ghost" size="sm" loading={skipping} onClick={() => void skip(status.version)}>
          {t("update.skip")}
        </Button>
      );
      footer = (
        <>
          <Button variant="secondary" onClick={later}>
            {t("update.later")}
          </Button>
          <Button variant="primary" iconRight={<ExternalLink />} onClick={() => void openExternal(status.release_url)}>
            {t("update.openRelease")}
          </Button>
        </>
      );
      break;
    case "downloading":
    case "ready":
    case "installing":
      title = t("update.titleInstalling", { version: status.version });
      body = <InstallProgress status={status} />;
      footerStart = <span className="flex items-center gap-1.5">{t("update.dontClose")}</span>;
      break;
    case "error":
      title = t("update.titleError");
      icon = <AlertCircle className="text-danger" />;
      body = (
        <Callout tone="danger" icon={<AlertCircle />} title={status.message}>
          {status.version ? t("update.errorHint") : null}
        </Callout>
      );
      footer = (
        <>
          <Button variant="secondary" onClick={() => setUi({ updateOpen: false })}>
            {t("update.later")}
          </Button>
          <Button
            variant="primary"
            icon={<RotateCw />}
            loading={status.version ? installing : checking}
            disabled={status.version !== null && running > 0}
            onClick={() => (status.version ? install() : void check())}

          >
            {t("update.errorRetry")}
          </Button>
        </>
      );
      break;
    default:
      title = t("update.upToDate");
      icon = <CircleCheck className="text-success" />;
      body = <p className="text-base text-fg-muted">{status.state === "up_to_date" ? t("update.upToDateBody", { version: status.current_version }) : t("update.checking")}</p>;
      footer = (
        <Button variant="secondary" onClick={() => setUi({ updateOpen: false })}>
          {t("common.close")}
        </Button>
      );
  }

  return (
    <Dialog
      open={open}
      onOpenChange={close}
      title={title}
      description={status.state === "available" ? t("update.description") : undefined}
      icon={icon}
      size="md"
      closable={!busy}
      dismissOnOutside={false}
      initialFocus="dialog"
      footer={footer}
      footerStart={footerStart}
    >
      {body}
    </Dialog>
  );
}

function VersionCompare({ current, next, date }: { current: string; next: string; date: string | null }) {
  const { t } = useT();
  return (
    <div className="flex items-center gap-4 rounded-lg border border-border bg-surface-2 px-4 py-3">
      <div className="min-w-0">
        <p className="text-xs text-fg-subtle">{t("update.current")}</p>
        <p className="font-display text-xl font-bold text-fg-muted tabular">{current}</p>
      </div>
      <ArrowRight className="size-4 shrink-0 text-fg-subtle" aria-hidden />
      <div className="min-w-0">
        <p className="text-xs text-fg-subtle">{t("update.new")}</p>
        <p className="font-display text-xl font-bold text-primary tabular">{next}</p>
      </div>
      {date ? <p className="ml-auto self-end text-sm text-fg-subtle">{date}</p> : null}
    </div>
  );
}

function Inline({ parts }: { parts: InlinePart[] }) {
  return (
    <>
      {parts.map((p, i) =>
        p.kind === "strong" ? (
          <strong key={i} className="font-semibold text-fg">
            {p.text}
          </strong>
        ) : p.kind === "code" ? (
          <code key={i} className="rounded bg-surface-active px-1 py-px font-mono text-[0.92em]">
            {p.text}
          </code>
        ) : (
          <span key={i}>{p.text}</span>
        ),
      )}
    </>
  );
}

/** Release notes as plain text with light markdown (headings, lists, bold, code): no HTML. */
function ReleaseNotes({ notes }: { notes: string | null }) {
  const { t } = useT();
  const blocks = parseReleaseNotes(notes);
  return (
    <section aria-labelledby="update-notes">
      <h3 id="update-notes" className="mb-1.5 text-sm font-semibold text-fg">
        {t("update.notes")}
      </h3>
      {blocks.length === 0 ? (
        <p className="text-sm text-fg-subtle">{t("update.noNotes")}</p>
      ) : (
        <div className="max-h-40 overflow-y-auto rounded-lg border border-border px-3.5 py-2.5 text-base text-fg-muted selectable">
          <div className="flex flex-col gap-2">
            {blocks.map((b, i) =>
              b.kind === "heading" ? (
                <p key={i} className="font-display text-md font-bold text-fg first:mt-0 [&:not(:first-child)]:mt-1">
                  <Inline parts={b.parts} />
                </p>
              ) : b.kind === "list" ? (
                <ul key={i} className="flex list-disc flex-col gap-1 pl-5 marker:text-fg-subtle">
                  {b.items.map((item, j) => (
                    <li key={j}>
                      <Inline parts={item} />
                    </li>
                  ))}
                </ul>
              ) : (
                <p key={i}>
                  <Inline parts={b.parts} />
                </p>
              ),
            )}
          </div>
        </div>
      )}
    </section>
  );
}

function Callout({ tone, icon, title, children }: { tone: "info" | "danger" | "pending" | "neutral"; icon: ReactNode; title: ReactNode; children?: ReactNode }) {
  return (
    <div
      className={cn(
        "flex gap-3 rounded-lg border px-3.5 py-3 [&>svg]:mt-0.5 [&>svg]:size-4 [&>svg]:shrink-0",
        tone === "info" && "border-info/30 bg-info-soft [&>svg]:text-info-fg",
        tone === "danger" && "border-danger/40 bg-danger-soft [&>svg]:text-danger-fg",
        tone === "pending" && "border-pending-border bg-pending-soft [&>svg]:text-pending-fg",
        tone === "neutral" && "border-border bg-surface-2 [&>svg]:text-fg-muted",
      )}
    >
      {icon}
      <div className="min-w-0 flex-1">
        <p className={cn("text-base font-medium", tone === "danger" ? "text-danger-fg" : "text-fg")}>{title}</p>
        {children ? <div className="mt-0.5 text-sm text-fg-muted">{children}</div> : null}
      </div>
    </div>
  );
}

/** What the restart means for the queue: pending actions survive, running ones block. */
function WhatHappens({ pending, running }: { pending: number; running: number }) {
  const { t, tn } = useT();
  return (
    <div className="flex flex-col gap-2">
      <Callout tone="neutral" icon={<RotateCw />} title={t("update.whatHappens")}>
        <p>{t("update.whatHappensBody")}</p>
        <p className={cn("mt-1.5 flex items-center gap-1.5", pending > 0 && "font-medium text-pending-fg")}>
          {pending > 0 ? <span className="size-1.5 shrink-0 rounded-full bg-pending" aria-hidden /> : null}
          {pending > 0 ? tn("update.pendingKept", pending) : t("update.pendingNone")}
        </p>
      </Callout>
      {running > 0 ? (
        <Callout tone="danger" icon={<AlertCircle />} title={tn("update.runningBlock", running)} />
      ) : null}
      <p className="flex items-center gap-1.5 text-xs text-fg-subtle">
        <ShieldCheck className="size-3.5 shrink-0" />
        {t("update.signed")}
      </p>
    </div>
  );
}

function InstallProgress({ status }: { status: Extract<UpdateStatus, { state: "downloading" | "ready" | "installing" }> }) {
  const { t, language } = useT();
  const fraction = status.state === "downloading" ? progressFraction(status.downloaded, status.total) : 1;
  const percent = status.state === "downloading" ? progressPercent(status.downloaded, status.total) : null;
  const label = status.state === "downloading" ? t("update.downloading") : status.state === "ready" ? t("update.verifying") : t("update.installing");
  const detail =
    status.state === "downloading"
      ? status.total
        ? t("update.downloadingOf", { done: formatBytes(status.downloaded, language), total: formatBytes(status.total, language) })
        : formatBytes(status.downloaded, language)
      : null;
  return (
    <div className="flex flex-col gap-3 py-2">
      {/* Only the phase is announced; the byte counts change several times a second. */}
      <p className="sr-only" aria-live="polite">
        {label}
      </p>
      <div className="flex items-baseline justify-between gap-3">
        <p className="flex items-center gap-2 text-base font-medium text-fg" aria-hidden>
          {status.state !== "downloading" ? <Spinner className="size-4" /> : null}
          {label}
        </p>
        {percent ? (
          <span className="font-display text-lg font-bold text-primary tabular" aria-hidden>
            {percent}
          </span>
        ) : null}
      </div>
      <div
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={fraction === null ? undefined : Math.round(fraction * 100)}
        aria-valuetext={[percent, detail].filter(Boolean).join(" · ") || label}
        className="h-2 overflow-hidden rounded-full bg-surface-active"
      >
        {fraction === null ? (
          <div className="h-full w-1/3 animate-shimmer rounded-full bg-primary/70" />
        ) : (
          <div className="h-full rounded-full bg-primary transition-[width] duration-200 ease-out" style={{ width: `${fraction * 100}%` }} />
        )}
      </div>
      {detail ? (
        <p className="text-sm text-fg-subtle tabular" aria-hidden>
          {detail}
        </p>
      ) : null}
    </div>
  );
}
