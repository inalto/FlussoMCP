import { BookOpen, KeyRound, Play, Send, Server, type LucideIcon } from "lucide-react";
import { Badge, type BadgeProps } from "@/components/ui";
import { cn } from "@/lib/cn";
import { useLocalT } from "@/i18n";
import type { ActivityKind } from "@/lib/api/types";
import { activityMessages, type ActivityKey } from "./messages";

export const KIND_ICON: Record<ActivityKind, LucideIcon> = {
  read: BookOpen,
  execute: Play,
  auth: KeyRound,
  system: Server,
};

export function kindIcon(kind: ActivityKind): LucideIcon {
  return KIND_ICON[kind];
}

const KIND_TONE: Record<ActivityKind, NonNullable<BadgeProps["tone"]>> = {
  read: "info",
  execute: "primary",
  auth: "neutral",
  system: "neutral",
};

const KIND_LABEL: Record<ActivityKind, ActivityKey> = {
  read: "kindLabelRead",
  execute: "kindLabelExecute",
  auth: "kindLabelAuth",
  system: "kindLabelSystem",
};

export function KindBadge({ kind, size }: { kind: ActivityKind; size?: "sm" | "md" }) {
  const lt = useLocalT(activityMessages);
  return (
    <Badge tone={KIND_TONE[kind]} size={size}>
      {lt(KIND_LABEL[kind])}
    </Badge>
  );
}

/** "Telegram · Mario Rossi": the row comes from the bot, and who acted there. */
export function OriginBadge({ actor, size = "md", className }: { actor: string | null; size?: "sm" | "md"; className?: string }) {
  const lt = useLocalT(activityMessages);
  return (
    <span
      title={actor ? lt("originBy", { name: actor }) : lt("originTelegramFull")}
      className={cn(
        "inline-flex max-w-[45%] shrink-0 items-center gap-1 rounded-full bg-telegram-soft font-medium whitespace-nowrap text-telegram-fg",
        size === "sm" ? "h-[18px] px-1.5 text-2xs [&_svg]:size-2.5" : "h-[22px] px-2 text-xs [&_svg]:size-3",
        className,
      )}
    >
      <Send aria-hidden />
      <span className="truncate">{actor ? `Telegram · ${actor}` : "Telegram"}</span>
    </span>
  );
}
