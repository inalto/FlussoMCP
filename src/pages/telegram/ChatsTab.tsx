import { useState } from "react";
import { Ban, ChevronRight, Ellipsis, Eraser, KeyRound, MessageSquareText, MessagesSquare, ShieldCheck, TriangleAlert, Undo2, UserCheck } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation, useSettings, useTelegramChats, useUpdateSettings } from "@/lib/api/hooks";
import type { TelegramChat, TelegramChatAccess, TelegramStatus } from "@/lib/api/types";
import { formatRelative } from "@/lib/format";
import { useNow } from "@/lib/hooks";
import { navigate } from "@/lib/router";
import { duplicateTitles, sortChats } from "@/lib/telegram";
import {
  Badge,
  Button,
  Card,
  ConfirmDialog,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  EmptyState,
  ErrorState,
  IconButton,
  Section,
  Skeleton,
  TagPicker,
  Tooltip,
  toast,
} from "@/components/ui";
import { NumberSetting } from "@/pages/settings/parts";
import { MessagesSheet } from "./MessagesSheet";
import { ChatAvatar, ChatKindIcon, useChatKindLabel, useTelegramT } from "./parts";

export function ChatsTab({ status }: { status: TelegramStatus }) {
  const { t } = useT();
  const { lt, ltn } = useTelegramT();
  const query = useTelegramChats();
  const settings = useSettings();
  const update = useUpdateSettings();
  const setAccess = useApiMutation("telegram_chat_set_access");
  const remove = useApiMutation("telegram_chat_delete");
  const [blocking, setBlocking] = useState<TelegramChat | null>(null);
  const [forgetting, setForgetting] = useState<TelegramChat | null>(null);
  const [viewing, setViewing] = useState<string | null>(null);
  const [showBlocked, setShowBlocked] = useState(false);

  const chats = query.data ?? [];
  const pending = chats.filter((c) => c.access === "pending").sort((a, b) => b.first_seen_at.localeCompare(a.first_seen_at));
  const allowed = sortChats(chats.filter((c) => c.access === "allowed"));
  const blocked = chats.filter((c) => c.access === "blocked").sort((a, b) => a.title.localeCompare(b.title));
  const viewed = chats.find((c) => c.id === viewing) ?? null;
  // A name is whatever the other side chose: two chats with the same one are told apart.
  const twins = duplicateTitles(chats);

  const change = (chat: TelegramChat, access: TelegramChatAccess) =>
    setAccess.mutateAsync({ id: chat.id, access }).then(
      () => {
        if (access === "allowed") toast.success(lt("chats.allowedDone", { name: chat.title }), { description: lt("chats.allowedDoneBody") });
        else if (access === "blocked") toast.info(lt("chats.blockedDone", { name: chat.title }));
        else toast.info(chat.access === "blocked" ? lt("chats.unblockedDone", { name: chat.title }) : lt("chats.revokedDone", { name: chat.title }));
      },
      (e: unknown) => {
        toast.error(lt("chats.accessFailed"), { description: errorMessage(e) });
        throw e;
      },
    );

  // Blocking deletes what was stored: ask first when there is something to lose.
  const block = (chat: TelegramChat) => (chat.message_count > 0 ? setBlocking(chat) : void change(chat, "blocked").catch(() => undefined));

  if (query.isLoading) {
    return (
      <div className="flex flex-col gap-3">
        <RowSkeleton />
        <RowSkeleton />
      </div>
    );
  }
  if (query.isError) return <ErrorState error={query.error} onRetry={() => void query.refetch()} />;

  const privacyOn = status.bot?.can_read_group_messages === false;
  const busy = setAccess.isPending;

  return (
    <div className="flex flex-col gap-6">
      {chats.length === 0 ? (
        <Card>
          <EmptyState icon={<MessagesSquare />} title={lt("chats.emptyTitle")} description={lt("chats.emptyBody")} />
        </Card>
      ) : null}

      {pending.length > 0 ? (
        <Section title={lt("chats.new")} description={lt("chats.newBody")} card={false}>
          <Card>
            <ul className="divide-y divide-border">
              {pending.map((c) => (
                <li key={c.id} className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-3">
                  <ChatAvatar name={c.title} muted />
                  <ChatHeading chat={c} duplicate={twins.has(c.id)} className="min-w-[180px] flex-1" />
                  <div className="flex shrink-0 items-center gap-1.5">
                    {/* Every row has the same buttons: the accessible name says which chat. */}
                    <Button size="sm" variant="primary" icon={<ShieldCheck />} disabled={busy} aria-label={lt("chats.allowLabel", { name: c.title })} onClick={() => void change(c, "allowed").catch(() => undefined)}>
                      {lt("chats.allow")}
                    </Button>
                    <Button size="sm" icon={<Ban />} disabled={busy} aria-label={lt("chats.blockLabel", { name: c.title })} onClick={() => block(c)}>
                      {lt("chats.block")}
                    </Button>
                    <ChatMenu chat={c} onForget={() => setForgetting(c)} onMessages={c.message_count > 0 ? () => setViewing(c.id) : undefined} />
                  </div>
                </li>
              ))}
            </ul>
          </Card>
        </Section>
      ) : null}

      {chats.length > 0 ? (
        <Section title={lt("chats.allowed")} description={lt("chats.allowedBody")} card={false}>
          {allowed.length === 0 ? (
            <Card className="px-4 py-5 text-center text-base text-fg-subtle">{lt("chats.noAllowed")}</Card>
          ) : (
            <div className="flex flex-col gap-3">
              {allowed.map((c) => (
                <AllowedChat key={c.id} chat={c} duplicate={twins.has(c.id)} busy={busy} onMessages={() => setViewing(c.id)} onRevoke={() => void change(c, "pending").catch(() => undefined)} onBlock={() => block(c)} onForget={() => setForgetting(c)} />
              ))}
            </div>
          )}
        </Section>
      ) : null}

      {blocked.length > 0 ? (
        <section className="flex flex-col gap-2.5">
          <button
            type="button"
            aria-expanded={showBlocked}
            aria-controls="tg-blocked"
            onClick={() => setShowBlocked((v) => !v)}
            className="flex items-center gap-1.5 self-start rounded-md py-1 pr-2 font-display text-md font-bold text-fg hover:text-primary"
          >
            <ChevronRight className={cn("size-4 transition-transform", showBlocked && "rotate-90")} aria-hidden />
            {ltn("chats.blocked", blocked.length)}
          </button>
          {showBlocked ? (
            <div id="tg-blocked" className="flex flex-col gap-2.5">
              <p className="text-sm text-fg-subtle">{lt("chats.blockedBody")}</p>
              <Card>
                <ul className="divide-y divide-border">
                  {blocked.map((c) => (
                    <li key={c.id} className="flex flex-wrap items-center gap-x-3 gap-y-2 px-4 py-3">
                      <ChatAvatar name={c.title} muted />
                      <ChatHeading chat={c} duplicate={twins.has(c.id)} className="min-w-[180px] flex-1" />
                      <div className="flex shrink-0 items-center gap-1.5">
                        <Button size="sm" icon={<Undo2 />} disabled={busy} aria-label={lt("chats.unblockLabel", { name: c.title })} onClick={() => void change(c, "pending").catch(() => undefined)}>
                          {lt("chats.unblock")}
                        </Button>
                        <ChatMenu chat={c} onForget={() => setForgetting(c)} />
                      </div>
                    </li>
                  ))}
                </ul>
              </Card>
            </div>
          ) : null}
        </section>
      ) : null}

      <Card className="divide-y divide-border">
        <NumberSetting
          title={lt("chats.retention")}
          description={lt("chats.retentionBody")}
          hint={lt("chats.retentionHint")}
          value={settings.data?.telegram.retention_days}
          min={1}
          max={365}
          unit={lt("chats.retentionUnit")}
          onCommit={(v) => update.mutateAsync({ patch: { telegram_retention_days: v } })}
        />
        <ul className="flex list-disc flex-col gap-1.5 py-3.5 pr-4 pl-9 text-sm text-fg-subtle">
          <li>{lt("chats.noteBefore")}</li>
          {privacyOn ? <li>{lt("chats.notePrivacy")}</li> : null}
          <li>
            {lt("chats.noteKeys")}{" "}
            <Button variant="link" size="sm" icon={<KeyRound />} onClick={() => navigate("keys")}>
              {lt("chats.goKeys")}
            </Button>
          </li>
        </ul>
      </Card>

      <MessagesSheet chat={viewed} onClose={() => setViewing(null)} />

      <ConfirmDialog
        open={!!blocking}
        onOpenChange={(o) => !o && setBlocking(null)}
        title={lt("chats.block.title", { name: blocking?.title ?? "" })}
        description={lt("chats.block.body")}
        confirmLabel={lt("chats.block")}
        destructive
        onConfirm={async () => {
          if (blocking) await change(blocking, "blocked");
        }}
      />
      <ConfirmDialog
        open={!!forgetting}
        onOpenChange={(o) => !o && setForgetting(null)}
        title={lt("chats.forget.title", { name: forgetting?.title ?? "" })}
        description={lt("chats.forget.body")}
        confirmLabel={lt("chats.forget")}
        cancelLabel={t("common.cancel")}
        destructive
        onConfirm={async () => {
          if (!forgetting) return;
          try {
            await remove.mutateAsync({ id: forgetting.id });
            toast.success(lt("chats.forget.done", { name: forgetting.title }));
          } catch (e) {
            toast.error(lt("chats.forget.failed"), { description: errorMessage(e) });
            throw e;
          }
        }}
      />
    </div>
  );
}

function RowSkeleton() {
  return (
    <Card className="flex items-center gap-3 p-4">
      <Skeleton className="size-10 rounded-full" />
      <div className="flex flex-1 flex-col gap-2">
        <Skeleton className="h-4 w-44" />
        <Skeleton className="h-3 w-64" />
      </div>
    </Card>
  );
}

/** Title, kind, @username, stable id and the badges of a chat. */
function ChatHeading({ chat, duplicate, className }: { chat: TelegramChat; duplicate?: boolean; className?: string }) {
  const { language } = useT();
  const { lt, ltn } = useTelegramT();
  const kindLabel = useChatKindLabel();
  const now = useNow(30_000);
  const meta =
    chat.access === "allowed"
      ? chat.message_count > 0
        ? `${ltn("chats.messages", chat.message_count)} · ${lt("chats.lastMessage", { when: formatRelative(chat.last_message_at, now, language) })}`
        : lt("chats.noMessages")
      : lt("chats.seen", { when: formatRelative(chat.first_seen_at, now, language) });
  return (
    <div className={cn("min-w-0", className)}>
      <p className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
        <span className="truncate font-display text-md font-bold text-fg">{chat.title}</span>
        {chat.is_approver ? (
          <Tooltip content={lt("chats.approverHint")}>
            <span tabIndex={0} className="inline-flex rounded-full">
              <Badge size="sm" tone="primary" icon={<UserCheck />}>
                {lt("chats.approverBadge")}
              </Badge>
            </span>
          </Tooltip>
        ) : null}
        {chat.live_title ? (
          <Tooltip content={lt("chats.renamedHint", { name: chat.live_title })}>
            <span tabIndex={0} className="inline-flex rounded-full">
              <Badge size="sm" tone="pending" icon={<TriangleAlert />}>
                {lt("chats.renamed")}
              </Badge>
            </span>
          </Tooltip>
        ) : null}
        {duplicate ? (
          <Tooltip content={lt("chats.duplicateHint")}>
            <span tabIndex={0} className="inline-flex rounded-full">
              <Badge size="sm" tone="pending">
                {lt("chats.duplicate")}
              </Badge>
            </span>
          </Tooltip>
        ) : null}
        {!chat.bot_present ? (
          <Tooltip content={lt("chats.botGoneHint")}>
            <span tabIndex={0} className="inline-flex rounded-full">
              <Badge size="sm" tone="pending">
                {lt("chats.botGone")}
              </Badge>
            </span>
          </Tooltip>
        ) : null}
      </p>
      <p className="mt-0.5 flex min-w-0 items-center gap-1.5 text-sm text-fg-subtle">
        <ChatKindIcon kind={chat.kind} className="size-3.5 shrink-0" />
        <span className="truncate">
          {kindLabel(chat.kind)}
          {chat.username ? <span className="selectable font-mono"> · @{chat.username}</span> : null}
          {" · "}
          {meta}
        </span>
      </p>
      {/* What does not change when a chat is renamed: shown whenever the name alone could mislead. */}
      {chat.live_title || duplicate ? (
        <p className="mt-0.5 text-sm text-pending-fg">
          {chat.live_title ? <>{lt("chats.renamedHint", { name: chat.live_title })} </> : null}
          <span className="selectable font-mono text-fg-subtle">{lt("chats.id", { id: chat.tg_chat_id })}</span>
        </p>
      ) : null}
    </div>
  );
}

function ChatMenu({ chat, onForget, onMessages, onRevoke, onBlock }: { chat: TelegramChat; onForget: () => void; onMessages?: () => void; onRevoke?: () => void; onBlock?: () => void }) {
  const { lt } = useTelegramT();
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton label={lt("chats.actions", { name: chat.title })} icon={<Ellipsis />} size="sm" noTooltip />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        {onMessages ? (
          <DropdownMenuItem icon={<MessageSquareText />} onSelect={onMessages}>
            {lt("chats.viewMessages")}
          </DropdownMenuItem>
        ) : null}
        {onRevoke ? (
          <DropdownMenuItem icon={<Undo2 />} onSelect={onRevoke} description={lt("chats.revokeHint")}>
            {lt("chats.revoke")}
          </DropdownMenuItem>
        ) : null}
        {onBlock ? (
          <DropdownMenuItem icon={<Ban />} onSelect={onBlock}>
            {lt("chats.block")}
          </DropdownMenuItem>
        ) : null}
        {onMessages || onRevoke || onBlock ? <DropdownMenuSeparator /> : null}
        <DropdownMenuItem icon={<Eraser />} destructive onSelect={onForget}>
          {lt("chats.forget")}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function AllowedChat({ chat, duplicate, busy, onMessages, onRevoke, onBlock, onForget }: { chat: TelegramChat; duplicate: boolean; busy: boolean; onMessages: () => void; onRevoke: () => void; onBlock: () => void; onForget: () => void }) {
  const { lt } = useTelegramT();
  const setTags = useApiMutation("tags_set_for_target");
  return (
    <Card className="flex flex-col gap-3 p-4 transition-colors hover:border-border-strong">
      <div className="flex flex-wrap items-start gap-x-3 gap-y-2">
        <ChatAvatar name={chat.title} />
        <ChatHeading chat={chat} duplicate={duplicate} className="min-w-[200px] flex-1" />
        <div className="flex shrink-0 items-center gap-1.5">
          <Button size="sm" icon={<MessageSquareText />} aria-label={lt("chats.viewMessagesLabel", { name: chat.title })} onClick={onMessages}>
            {lt("chats.viewMessages")}
          </Button>
          <Button size="sm" variant="ghost" icon={<Undo2 />} disabled={busy} aria-label={lt("chats.revokeLabel", { name: chat.title })} onClick={onRevoke}>
            {lt("chats.revoke")}
          </Button>
          <ChatMenu chat={chat} onForget={onForget} onBlock={onBlock} />
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 border-t border-border pt-3">
        <span className="text-sm font-medium text-fg-muted">{lt("chats.tags")}</span>
        <TagPicker
          value={chat.tag_ids}
          placeholder={lt("chats.addTag")}
          disabled={setTags.isPending}
          onChange={(ids) =>
            setTags.mutate({ target_kind: "telegram_chat", target_id: chat.id, tag_ids: ids }, { onError: (e) => toast.error(lt("chats.tagsFailed"), { description: errorMessage(e) }) })
          }
        />
      </div>
    </Card>
  );
}
