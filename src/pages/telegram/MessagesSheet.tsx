import { useEffect, useRef, useState } from "react";
import { Bot, EyeOff, History, Paperclip, Trash2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { errorMessage, invoke } from "@/lib/api";
import { useApiMutation, useTelegramMessages } from "@/lib/api/hooks";
import type { TelegramChat, TelegramMessage } from "@/lib/api/types";
import { formatDate, formatTime } from "@/lib/format";
import { Button, ConfirmDialog, EmptyState, ErrorState, Sheet, Skeleton, toast } from "@/components/ui";
import { useTelegramT } from "./parts";

const LIMIT = 200;
/** The engine keeps at most this many messages per chat (`TELEGRAM_MAX_MESSAGES_PER_CHAT`). */
const MAX_STORED = 1000;

/** Everything FlussoMCP stored of one chat: exactly what the AI can read. */
export function MessagesSheet({ chat, onClose }: { chat: TelegramChat | null; onClose: () => void }) {
  const { language } = useT();
  const { lt, ltn } = useTelegramT();
  // Keep the last chat while the sheet animates out.
  const last = useRef(chat);
  if (chat) last.current = chat;
  const shown = chat ?? last.current;
  const query = useTelegramMessages(chat?.id, LIMIT);
  const clear = useApiMutation("telegram_messages_clear");
  const [confirming, setConfirming] = useState(false);
  const endRef = useRef<HTMLDivElement>(null);

  // Pages older than the latest one, loaded on request (`before` = the oldest message shown).
  // The latest page stays live; these are kept beside it until the sheet shows another chat.
  const [older, setOlder] = useState<{ chatId: string; items: TelegramMessage[] }>({ chatId: "", items: [] });
  const [loadingOlder, setLoadingOlder] = useState(false);
  const latest = query.data?.items ?? [];
  const latestIds = new Set(latest.map((m) => m.id));
  const earlier = older.chatId === chat?.id ? older.items.filter((m) => !latestIds.has(m.id)) : [];
  const items = [...earlier, ...latest];
  const total = query.data?.total ?? 0;
  const newest = latest.length ? latest[latest.length - 1].id : null;
  const oldest = items.length ? items[0].id : null;
  const loadOlder = async () => {
    if (!chat || !oldest || loadingOlder) return;
    setLoadingOlder(true);
    try {
      const page = await invoke("telegram_messages_list", { chat_id: chat.id, limit: LIMIT, before: oldest });
      setOlder({ chatId: chat.id, items: [...page.items, ...earlier] });
    } catch (e) {
      toast.error(lt("msgs.loadOlderFailed"), { description: errorMessage(e) });
    } finally {
      setLoadingOlder(false);
    }
  };
  // Newest at the bottom, like a chat: start (and stay) there.
  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [newest, chat?.id]);

  const byId = new Map(items.map((m) => [m.id, m]));
  let lastDay = "";

  return (
    <>
      <Sheet
        open={!!chat}
        onOpenChange={(o) => !o && onClose()}
        title={lt("msgs.title", { name: shown?.title ?? "" })}
        description={lt("msgs.description")}
        width={480}
        footer={
          <>
            <span className="mr-auto text-sm text-fg-subtle tabular" aria-live="polite">
              {total > items.length ? lt("msgs.showing", { shown: items.length, total }) : ltn("msgs.count", total)}
            </span>
            <Button variant="ghost" icon={<Trash2 />} disabled={total === 0} onClick={() => setConfirming(true)}>
              {lt("msgs.clear")}
            </Button>
          </>
        }
      >
        {shown && shown.access !== "allowed" ? (
          <p className="mb-3 flex items-start gap-2 rounded-lg bg-pending-soft px-3 py-2.5 text-sm text-pending-fg">
            <EyeOff className="mt-0.5 size-3.5 shrink-0" aria-hidden />
            {lt("msgs.notAllowed")}
          </p>
        ) : null}
        {query.isLoading ? (
          <div className="flex flex-col gap-3">
            <Skeleton className="h-12 w-3/4 rounded-xl" />
            <Skeleton className="h-16 w-2/3 rounded-xl" />
            <Skeleton className="ml-auto h-12 w-3/5 rounded-xl" />
          </div>
        ) : query.isError ? (
          <ErrorState error={query.error} onRetry={() => void query.refetch()} />
        ) : items.length === 0 ? (
          <EmptyState size="sm" title={lt("msgs.empty")} description={lt("msgs.emptyBody")} />
        ) : (
          <ol className="flex flex-col gap-2">
            {total > items.length ? (
              <li className="flex flex-col items-center gap-1 pb-1">
                <Button size="sm" icon={<History />} loading={loadingOlder} onClick={() => void loadOlder()}>
                  {lt("msgs.loadOlder")}
                </Button>
              </li>
            ) : total >= MAX_STORED ? (
              <li className="pb-1 text-center text-xs text-fg-subtle">{lt("msgs.cap")}</li>
            ) : null}
            {items.map((m) => {
              const day = formatDate(m.date, language);
              const showDay = day !== lastDay;
              lastDay = day;
              return (
                <li key={m.id} className="flex flex-col gap-2">
                  {showDay ? <p className="my-1 self-center rounded-full bg-neutral-soft px-2.5 py-0.5 text-xs font-medium text-neutral-fg">{day}</p> : null}
                  <MessageBubble message={m} replyTo={m.reply_to_id ? (byId.get(m.reply_to_id) ?? null) : null} time={formatTime(m.date, language)} />
                </li>
              );
            })}
          </ol>
        )}
        <div ref={endRef} />
      </Sheet>

      <ConfirmDialog
        open={confirming}
        onOpenChange={setConfirming}
        title={lt("msgs.clear.title", { name: shown?.title ?? "" })}
        description={lt("msgs.clear.body")}
        confirmLabel={lt("msgs.clear")}
        destructive
        onConfirm={async () => {
          if (!shown) return;
          try {
            await clear.mutateAsync({ chat_id: shown.id });
            setOlder({ chatId: "", items: [] });
            toast.success(lt("msgs.clear.done"));
          } catch (e) {
            toast.error(lt("msgs.clear.failed"), { description: errorMessage(e) });
            throw e;
          }
        }}
      />
    </>
  );
}

function MessageBubble({ message: m, replyTo, time }: { message: TelegramMessage; replyTo: TelegramMessage | null; time: string }) {
  const { lt } = useTelegramT();
  const out = m.direction === "out";
  const sender = out ? lt("msgs.sentByAi") : (m.sender_name ?? lt("msgs.unknownSender"));
  return (
    <div className={cn("flex max-w-[88%] flex-col gap-1 rounded-xl border px-3 py-2", out ? "self-end rounded-br-sm border-transparent bg-telegram-soft" : "self-start rounded-bl-sm border-border bg-surface")}>
      <p className={cn("flex items-center gap-1.5 text-xs font-bold", out ? "text-telegram-fg" : "text-fg-muted")}>
        {out ? <Bot className="size-3.5" aria-hidden /> : null}
        <span className="truncate">{sender}</span>
        {!out && m.sender_username ? <span className="truncate font-mono font-normal text-fg-subtle">@{m.sender_username}</span> : null}
      </p>
      {replyTo ? (
        <p className="line-clamp-2 border-l-2 border-telegram pl-2 text-xs text-fg-subtle">
          <span className="font-medium">{replyTo.direction === "out" ? lt("msgs.sentByAi") : (replyTo.sender_name ?? lt("msgs.unknownSender"))}: </span>
          {replyTo.text}
        </p>
      ) : null}
      {m.kind === "media" ? (
        <p className="flex items-center gap-1.5 text-xs text-fg-subtle">
          <Paperclip className="size-3" aria-hidden />
          {lt("msgs.media")}
        </p>
      ) : null}
      {m.text ? <p className="selectable text-base break-words whitespace-pre-wrap text-fg">{m.text}</p> : null}
      <time dateTime={m.date} className="self-end text-2xs text-fg-subtle tabular">
        {time}
      </time>
    </div>
  );
}
