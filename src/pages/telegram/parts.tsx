import { useMemo, type ReactNode } from "react";
import qrcode from "qrcode-generator";
import { Megaphone, User, Users } from "lucide-react";
import { cn } from "@/lib/cn";
import { useLocalT, useT, type TParams } from "@/i18n";
import type { ConnectionTestResult, TelegramBot, TelegramChatKind, TelegramConnection } from "@/lib/api/types";
import { connectionTone, initials } from "@/lib/telegram";
import { StatusDot, toast } from "@/components/ui";
import { telegramMessages, type TelegramKey } from "./messages";

/** Keys of the page dictionary that have `_one` / `_other` variants, without the suffix. */
type PluralBase<K extends string> = K extends `${infer B}_other` ? B : never;
export type TelegramPluralKey = PluralBase<TelegramKey>;

/** `useLocalT` of the page plus plurals (`ltn("chats.messages", 3)`). */
export function useTelegramT() {
  const lt = useLocalT(telegramMessages);
  return useMemo(() => {
    const ltn = (key: TelegramPluralKey, count: number, params?: TParams) => lt(`${key}_${count === 1 ? "one" : "other"}` as TelegramKey, { count, ...params });
    return { lt, ltn };
  }, [lt]);
}

/**
 * The outcome of «Invia prova», told as it is: success only when the test message was delivered
 * (or there is nobody to write to, which is said), a warning when the bot answers but the
 * message did not arrive, an error otherwise.
 */
export function testToast(r: ConnectionTestResult, lt: ReturnType<typeof useTelegramT>["lt"]): void {
  if (r.ok) {
    if (r.details.length === 0) toast.info(lt("bot.testNoApprovers"), { description: r.message });
    else toast.success(lt("bot.testOk"), { description: [r.message, ...r.details].join(" · ") });
  } else if (r.error_code === "not_delivered") toast({ tone: "warning", title: lt("bot.testNotDelivered"), description: r.message, duration: 12_000 });
  else toast.error(lt("bot.testFail"), { description: r.message });
}

/**
 * QR code drawn locally as SVG (the link carries the one-time code: it must never be sent to an
 * online QR service). Always dark on white, with the quiet zone, so phones read it in dark theme.
 */
export function QrCode({ value, size = 168, label, className }: { value: string; size?: number; label: string; className?: string }) {
  const { path, count } = useMemo(() => {
    const qr = qrcode(0, "M");
    qr.addData(value);
    qr.make();
    const n = qr.getModuleCount();
    let d = "";
    for (let r = 0; r < n; r += 1) {
      let c = 0;
      while (c < n) {
        if (!qr.isDark(r, c)) {
          c += 1;
          continue;
        }
        let run = 1;
        while (c + run < n && qr.isDark(r, c + run)) run += 1;
        d += `M${c} ${r}h${run}v1h-${run}z`;
        c += run;
      }
    }
    return { path: d, count: n };
  }, [value]);
  const quiet = 4;
  const box = count + quiet * 2;
  return (
    <svg
      role="img"
      aria-label={label}
      width={size}
      height={size}
      viewBox={`${-quiet} ${-quiet} ${box} ${box}`}
      shapeRendering="crispEdges"
      className={cn("shrink-0 rounded-lg border border-border bg-white", className)}
    >
      <path d={path} fill="#000" />
    </svg>
  );
}

const KIND_ICONS: Record<TelegramChatKind, typeof User> = { private: User, group: Users, supergroup: Users, channel: Megaphone };

export function ChatKindIcon({ kind, className }: { kind: TelegramChatKind; className?: string }) {
  const Icon = KIND_ICONS[kind];
  return <Icon className={className} aria-hidden />;
}

/** Round tile with the initials of a chat or a person, in the Telegram colour. */
export function ChatAvatar({ name, size = "md", muted, className }: { name: string; size?: "sm" | "md" | "lg"; muted?: boolean; className?: string }) {
  return (
    <span
      aria-hidden
      className={cn(
        "flex shrink-0 items-center justify-center rounded-full font-display font-bold",
        size === "sm" ? "size-7 text-2xs" : size === "lg" ? "size-12 text-md" : "size-10 text-sm",
        muted ? "bg-neutral-soft text-neutral-fg" : "bg-telegram-soft text-telegram-fg",
        className,
      )}
    >
      {initials(name)}
    </span>
  );
}

/** Dot and label of the connection ("In linea", "Token rifiutato"…). */
export function ConnectionPill({ connection, className }: { connection: TelegramConnection; className?: string }) {
  const { lt } = useTelegramT();
  const tone = connectionTone(connection);
  return (
    <span
      role="status"
      className={cn(
        "inline-flex h-7 items-center gap-2 rounded-full border border-border bg-surface px-3 text-sm font-medium",
        tone === "danger" ? "text-danger-fg" : tone === "pending" ? "text-pending-fg" : tone === "success" ? "text-fg" : "text-fg-muted",
        className,
      )}
    >
      <StatusDot tone={tone} pulse={connection.state === "connecting"} />
      {lt(`state.${connection.state}`)}
    </span>
  );
}

/** Identity of the bot: avatar, name, @username. */
export function BotIdentity({ bot, children, className }: { bot: TelegramBot; children?: ReactNode; className?: string }) {
  return (
    <div className={cn("flex min-w-0 items-center gap-3", className)}>
      <ChatAvatar name={bot.name} size="lg" />
      <div className="min-w-0 flex-1">
        <p className="truncate font-display text-md font-bold text-fg">{bot.name}</p>
        <p className="selectable truncate font-mono text-sm text-fg-muted">@{bot.username}</p>
        {children}
      </div>
    </div>
  );
}

/** Label of a chat kind from the shared dictionary ("Gruppo", "Canale"…). */
export function useChatKindLabel() {
  const { t } = useT();
  return (kind: TelegramChatKind) => t(`tg.kind.${kind}`);
}

/** Numbered step of a how-to list. */
export function HowToStep({ n, title, children }: { n: number; title: string; children: ReactNode }) {
  return (
    <li className="flex gap-3">
      <span className="mt-0.5 flex size-6 shrink-0 items-center justify-center rounded-full bg-primary-soft font-display text-xs font-bold text-primary-soft-fg">{n}</span>
      <div className="min-w-0">
        <p className="text-base font-medium text-fg">{title}</p>
        <p className="mt-0.5 text-sm text-fg-subtle">{children}</p>
      </div>
    </li>
  );
}
