import { BookOpen, KeyRound, Play, Server, type LucideIcon } from "lucide-react";
import { Badge, type BadgeProps } from "@/components/ui";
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
