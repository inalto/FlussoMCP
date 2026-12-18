import { useState } from "react";
import { Lock, ShieldAlert, UserMinus, UserPlus, Users } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation, useSettings, useTelegramApprovers, useUpdateSettings } from "@/lib/api/hooks";
import type { SettingsPatch, TelegramApprover, TelegramDetail, TelegramStatus } from "@/lib/api/types";
import { formatDate, formatRelative } from "@/lib/format";
import { useNow } from "@/lib/hooks";
import { MAX_APPROVERS, canLink } from "@/lib/telegram";
import { Button, Card, ConfirmDialog, EmptyState, ErrorState, Section, SegmentedControl, Skeleton, Switch, Tooltip, toast } from "@/components/ui";
import { ChatAvatar, useTelegramT } from "./parts";

const DETAILS: TelegramDetail[] = ["minimal", "summary", "preview"];

export function ApprovalsTab({ status, onAddApprover }: { status: TelegramStatus; onAddApprover: () => void }) {
  const { language } = useT();
  const { lt } = useTelegramT();
  const settings = useSettings();
  const update = useUpdateSettings();
  const approvers = useTelegramApprovers();
  const revoke = useApiMutation("telegram_approver_revoke");
  const [removing, setRemoving] = useState<TelegramApprover | null>(null);
  const now = useNow(30_000);

  const tg = settings.data?.telegram;
  const save = (patch: SettingsPatch) => update.mutate({ patch }, { onError: (e) => toast.error(lt("saveFailed"), { description: errorMessage(e) }) });

  const linkable = canLink(status);
  const full = status.approvers >= MAX_APPROVERS;
  const addButton = (
    <Tooltip content={full ? lt("link.full") : lt("link.notOnline")} disabled={linkable}>
      {/* The wrapper keeps the tooltip reachable while the button is disabled. */}
      <span tabIndex={linkable ? undefined : 0} className="inline-flex rounded-md">
        <Button size="sm" icon={<UserPlus />} disabled={!linkable} onClick={onAddApprover}>
          {lt("appr.add")}
        </Button>
      </span>
    </Tooltip>
  );

  const detail = tg?.detail ?? "summary";

  return (
    <div className="flex flex-col gap-6">
      <Section title={lt("appr.approvers")} description={lt("appr.approversBody")} actions={addButton} card={false}>
        {approvers.isLoading ? (
          <Card className="flex items-center gap-3 p-4">
            <Skeleton className="size-10 rounded-full" />
            <div className="flex flex-1 flex-col gap-2">
              <Skeleton className="h-4 w-40" />
              <Skeleton className="h-3 w-56" />
            </div>
          </Card>
        ) : approvers.isError ? (
          <Card>
            <ErrorState error={approvers.error} onRetry={() => void approvers.refetch()} />
          </Card>
        ) : (approvers.data ?? []).length === 0 ? (
          <Card>
            <EmptyState
              size="sm"
              icon={<Users />}
              title={lt("appr.none")}
              description={lt("appr.noneBody")}
              actions={
                linkable ? (
                  <Button variant="primary" icon={<UserPlus />} onClick={onAddApprover}>
                    {lt("banner.no_approvers.action")}
                  </Button>
                ) : undefined
              }
            />
          </Card>
        ) : (
          <Card>
            <ul className="divide-y divide-border">
              {(approvers.data ?? []).map((a) => (
                <li key={a.id} className="flex items-center gap-3 px-4 py-3">
                  <ChatAvatar name={a.name} />
                  <div className="min-w-0 flex-1">
                    <p className="flex min-w-0 items-baseline gap-2">
                      <span className="truncate text-base font-medium text-fg">{a.name}</span>
                      {a.username ? <span className="selectable truncate font-mono text-sm text-fg-subtle">@{a.username}</span> : null}
                    </p>
                    <p className="truncate text-sm text-fg-subtle">
                      {lt("appr.linkedOn", { date: formatDate(a.linked_at, language) })}
                      {" · "}
                      {a.last_seen_at ? lt("appr.lastSeen", { when: formatRelative(a.last_seen_at, now, language) }) : lt("appr.neverSeen")}
                    </p>
                  </div>
                  <Button size="sm" variant="ghost" icon={<UserMinus />} aria-label={lt("appr.removeLabel", { name: a.name })} onClick={() => setRemoving(a)}>
                    {lt("appr.remove")}
                  </Button>
                </li>
              ))}
            </ul>
          </Card>
        )}
      </Section>

      <Section title={lt("appr.detail")} description={lt("appr.detailBody")}>
        <div className="flex flex-col gap-4 lg:flex-row lg:items-start">
          <div className="flex min-w-0 flex-1 flex-col gap-3">
            <SegmentedControl<TelegramDetail>
              aria-label={lt("appr.detail")}
              value={detail}
              onValueChange={(v) => save({ telegram_detail: v })}
              options={DETAILS.map((d) => ({ value: d, label: lt(`appr.detail.${d}`) }))}
              className="self-start"
            />
            <p className="text-base text-fg-muted" aria-live="polite">
              {lt(`appr.detail.${detail}Hint`)}
            </p>
            <p className="flex items-start gap-2 rounded-lg border border-border bg-surface-2 px-3 py-2.5 text-sm text-fg-muted">
              <Lock className="mt-0.5 size-3.5 shrink-0" aria-hidden />
              {lt("appr.privacy")}
            </p>
            <p className="flex items-start gap-2 text-sm text-fg-subtle">
              <ShieldAlert className="mt-0.5 size-3.5 shrink-0" aria-hidden />
              {lt("appr.irreversible")}
            </p>
          </div>
          <ExampleMessage detail={detail} />
        </div>
      </Section>

      <Card className="px-4 py-3.5">
        {tg ? (
          <Switch checked={tg.notify_updates} disabled={update.isPending} onCheckedChange={(v) => save({ telegram_notify_updates: v })} label={lt("appr.updates")} description={lt("appr.updatesBody")} />
        ) : (
          <Skeleton className="h-10 w-full" />
        )}
      </Card>

      <Section title={lt("appr.commands")} description={lt("appr.commandsBody")}>
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-sm">
          {(["pending", "status", "pause", "resume", "help"] as const).map((c) => (
            <div key={c} className="contents">
              <dt className="selectable font-mono text-fg">/{c}</dt>
              <dd className="text-fg-subtle">{lt(`appr.cmd.${c}`)}</dd>
            </div>
          ))}
        </dl>
      </Section>

      <ConfirmDialog
        open={!!removing}
        onOpenChange={(o) => !o && setRemoving(null)}
        title={lt("appr.remove.title", { name: removing?.name ?? "" })}
        description={lt("appr.remove.body")}
        confirmLabel={lt("appr.remove")}
        destructive
        onConfirm={async () => {
          if (!removing) return;
          try {
            await revoke.mutateAsync({ id: removing.id });
            toast.success(lt("appr.remove.done", { name: removing.name }));
          } catch (e) {
            toast.error(lt("appr.remove.failed"), { description: errorMessage(e) });
            throw e;
          }
        }}
      />
    </div>
  );
}

/** What the approver sees on the phone at each detail level (static sample, not real data). */
function ExampleMessage({ detail }: { detail: TelegramDetail }) {
  const { lt } = useTelegramT();
  const muted = "text-fg-muted";
  return (
    <figure className="w-full shrink-0 lg:w-[300px]">
      <figcaption className="mb-1.5 text-xs font-medium text-fg-subtle">{lt("appr.example")}</figcaption>
      <div className="rounded-xl border border-border bg-surface-2 p-3">
        <div className="rounded-xl rounded-tl-sm border border-border bg-surface px-3 py-2.5 text-sm shadow-xs">
          <p className="mb-1 text-xs font-bold text-telegram-fg">{lt("ex.botName")}</p>
          {detail === "minimal" ? (
            <p className="text-fg">{lt("ex.minimal")}</p>
          ) : (
            <div className="flex flex-col gap-0.5 text-fg">
              <p className="font-bold">{lt("ex.title")}</p>
              <p>
                {lt("ex.tool")} · <code className="font-mono text-xs">mail_send</code>
              </p>
              <p>{lt("ex.key")}</p>
              <p>{lt("ex.summary")}</p>
              {/* Who receives it is shown from the summary level: To and Cc on their own lines. */}
              <p>{lt("ex.to")}</p>
              <p>{lt("ex.cc")}</p>
              <p className={muted}>{lt("ex.tags")}</p>
              <p className={muted}>{lt("ex.expires")}</p>
              {detail === "preview" ? (
                <>
                  <p>{lt("ex.subject")}</p>
                  {/* Like the real card: the body is a quote, not a block of code. */}
                  <blockquote className={cn("my-0.5 border-l-2 border-telegram pl-2", muted)}>{lt("ex.body")}</blockquote>
                  <p>{lt("ex.attachment")}</p>
                </>
              ) : null}
              <p className={cn("mt-1 text-xs", muted)}>{lt("ex.edit")}</p>
            </div>
          )}
        </div>
        <div className="mt-1.5 flex gap-1.5" aria-hidden>
          {detail !== "minimal" ? <span className="flex h-7 flex-1 items-center justify-center rounded-md bg-telegram-soft text-sm font-medium text-telegram-fg">{lt("ex.approve")}</span> : null}
          <span className="flex h-7 flex-1 items-center justify-center rounded-md bg-telegram-soft text-sm font-medium text-telegram-fg">{lt("ex.reject")}</span>
        </div>
      </div>
    </figure>
  );
}
