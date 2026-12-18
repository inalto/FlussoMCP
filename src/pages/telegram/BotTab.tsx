import { useState } from "react";
import { ExternalLink, KeyRound, Send, ShieldAlert, Unplug } from "lucide-react";
import { useT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation, useSettings, useTelegramChats, useUpdateSettings } from "@/lib/api/hooks";
import type { TelegramStatus } from "@/lib/api/types";
import { openExternal } from "@/lib/clipboard";
import { formatRelative } from "@/lib/format";
import { useNow } from "@/lib/hooks";
import { Button, Card, ConfirmDialog, Skeleton, Switch, toast } from "@/components/ui";
import { BotIdentity, ConnectionPill, testToast, useTelegramT } from "./parts";

export function BotTab({ status, onReplaceToken }: { status: TelegramStatus; onReplaceToken: () => void }) {
  const { language } = useT();
  const { lt, ltn } = useTelegramT();
  const test = useApiMutation("telegram_test");
  const disconnect = useApiMutation("telegram_disconnect");
  const chats = useTelegramChats();
  const settings = useSettings();
  const update = useUpdateSettings();
  const [confirming, setConfirming] = useState(false);
  const now = useNow(30_000);
  const bot = status.bot;
  const c = status.connection;
  const chatCount = chats.data?.length ?? status.chats_allowed + status.chats_pending;

  const runTest = () =>
    test.mutate(
      {},
      {
        onSuccess: (r) => testToast(r, lt),
        onError: (e) => toast.error(lt("bot.testFail"), { description: errorMessage(e) }),
      },
    );

  return (
    <div className="flex flex-col gap-6">
      {/* The master switch of the whole bot (approvals, chats for the AI, sending): it lives here,
          not among the approvals. After an import or a restore only the notice at the top
          switches it back on, so that the review is not skipped by accident. */}
      <Card className="px-4 py-3.5">
        {settings.data ? (
          <Switch
            checked={settings.data.telegram.enabled}
            disabled={update.isPending || status.needs_review}
            onCheckedChange={(v) =>
              update.mutate(
                { patch: { telegram_enabled: v } },
                { onSuccess: () => toast.info(v ? lt("turnedOn") : lt("turnedOff")), onError: (e) => toast.error(lt("saveFailed"), { description: errorMessage(e) }) },
              )
            }
            label={lt("bot.enable")}
            description={status.needs_review ? `${lt("bot.enableBody")} ${lt("bot.enableReview")}` : lt("bot.enableBody")}
          />
        ) : (
          <Skeleton className="h-10 w-full" />
        )}
      </Card>

      <Card className="flex flex-col gap-4 p-4">
        <div className="flex flex-wrap items-start gap-3">
          {bot ? (
            <BotIdentity bot={bot} className="min-w-[220px] flex-1">
              <p className="mt-1 text-sm text-fg-subtle">
                {lt("bot.id", { id: bot.id })}
                {bot.can_read_group_messages === null ? null : <> · {bot.can_read_group_messages ? lt("bot.privacyOff") : lt("bot.privacyOn")}</>}
              </p>
            </BotIdentity>
          ) : null}
          <div className="flex shrink-0 flex-col items-end gap-1">
            <ConnectionPill connection={c} />
            {c.state === "online" ? <span className="text-xs text-fg-subtle">{lt("onlineSince", { when: formatRelative(c.since, now, language) })}</span> : null}
          </div>
        </div>
        {c.state === "offline" && c.error ? <p className="selectable rounded-md bg-pending-soft px-2.5 py-1.5 font-mono text-xs break-words text-pending-fg">{c.error}</p> : null}
        <div className="flex flex-wrap items-center gap-2 border-t border-border pt-3">
          <Button icon={<Send />} loading={test.isPending} onClick={runTest}>
            {test.isPending ? lt("bot.testing") : lt("bot.test")}
          </Button>
          {bot ? (
            <Button variant="ghost" icon={<ExternalLink />} onClick={() => void openExternal(`https://t.me/${bot.username}`)}>
              {lt("bot.openChat")}
            </Button>
          ) : null}
          <p className="basis-full text-sm text-fg-subtle">{lt("bot.testBody")}</p>
        </div>
      </Card>

      <Card className="divide-y divide-border">
        <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3.5">
          <div className="max-w-[460px] min-w-0 flex-1 basis-[260px]">
            <p className="text-base font-medium text-fg">{lt("bot.replace")}</p>
            <p className="mt-0.5 text-sm text-fg-subtle">{lt("bot.replaceBody")}</p>
          </div>
          <Button icon={<KeyRound />} onClick={onReplaceToken}>
            {lt("bot.replace")}
          </Button>
        </div>
        <div className="flex gap-2.5 px-4 py-3.5">
          <ShieldAlert className="mt-0.5 size-4 shrink-0 text-pending-fg" aria-hidden />
          <div className="min-w-0">
            <p className="text-base font-medium text-fg">{lt("bot.compromised")}</p>
            <p className="mt-0.5 text-sm text-fg-subtle">{lt("bot.compromisedBody")}</p>
          </div>
        </div>
      </Card>

      <section aria-labelledby="tg-danger" className="flex flex-col gap-2.5">
        <h2 id="tg-danger" className="font-display text-md font-bold text-fg">
          {lt("bot.danger")}
        </h2>
        <Card className="flex flex-wrap items-center justify-between gap-3 border-danger/30 px-4 py-3.5">
          <div className="max-w-[460px] min-w-0 flex-1 basis-[260px]">
            <p className="text-base font-medium text-fg">{lt("bot.disconnect")}</p>
            <p className="mt-0.5 text-sm text-fg-subtle">{lt("bot.disconnectBody")}</p>
          </div>
          <Button variant="danger" icon={<Unplug />} onClick={() => setConfirming(true)}>
            {lt("bot.disconnect")}
          </Button>
        </Card>
      </section>

      <ConfirmDialog
        open={confirming}
        onOpenChange={setConfirming}
        title={lt("bot.disconnect.title", { username: bot?.username ?? "" })}
        description={lt("bot.disconnect.body")}
        confirmLabel={lt("bot.disconnect.confirm")}
        destructive
        onConfirm={async () => {
          try {
            await disconnect.mutateAsync({});
            toast.success(lt("bot.disconnect.done"));
          } catch (e) {
            toast.error(lt("bot.disconnect.failed"), { description: errorMessage(e) });
            throw e;
          }
        }}
      >
        <ul className="flex list-disc flex-col gap-1 pl-5 text-base text-fg-muted">
          <li>{lt("bot.disconnect.token")}</li>
          {status.approvers > 0 ? <li>{ltn("bot.disconnect.approvers", status.approvers)}</li> : null}
          {chatCount > 0 ? <li>{ltn("bot.disconnect.chats", chatCount)}</li> : null}
          <li>{lt("bot.disconnect.rules")}</li>
        </ul>
        <p className="mt-3 text-sm text-fg-subtle">{lt("bot.disconnect.keeps")}</p>
      </ConfirmDialog>
    </div>
  );
}
