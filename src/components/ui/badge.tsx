import type { HTMLAttributes, ReactNode } from "react";
import { X } from "lucide-react";
import { cn } from "@/lib/cn";

export type BadgeTone = "neutral" | "primary" | "pending" | "success" | "danger" | "info" | "outline";

const tones: Record<BadgeTone, string> = {
  neutral: "bg-neutral-soft text-neutral-fg",
  primary: "bg-primary-soft text-primary-soft-fg",
  pending: "bg-pending-soft text-pending-fg",
  success: "bg-success-soft text-success-fg",
  danger: "bg-danger-soft text-danger-fg",
  info: "bg-info-soft text-info-fg",
  outline: "border border-border-strong text-fg-muted",
};

export interface BadgeProps extends HTMLAttributes<HTMLSpanElement> {
  tone?: BadgeTone;
  size?: "sm" | "md";
  icon?: ReactNode;
  /** Leading colored dot. */
  dot?: boolean;
}

export function Badge({ tone = "neutral", size = "md", icon, dot, className, children, ...props }: BadgeProps) {
  return (
    <span
      className={cn(
        "inline-flex shrink-0 items-center gap-1 rounded-full font-medium whitespace-nowrap [&_svg]:size-3",
        size === "sm" ? "h-[18px] px-1.5 text-2xs" : "h-5 px-2 text-xs",
        tones[tone],
        className,
      )}
      {...props}
    >
      {dot ? <span className="size-1.5 rounded-full bg-current" aria-hidden /> : null}
      {icon}
      {children}
    </span>
  );
}

/** Small numeric counter (sidebar, tabs). `pending` tone uses solid amber. */
export function CountBadge({ count, tone = "neutral", className }: { count: number; tone?: "neutral" | "pending" | "primary"; className?: string }) {
  if (count <= 0) return null;
  return (
    <span
      className={cn(
        "inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-full px-1.5 font-display text-2xs font-bold tabular",
        tone === "pending" && "bg-pending text-[#3d2400]",
        tone === "neutral" && "bg-neutral-soft text-neutral-fg",
        tone === "primary" && "bg-primary text-primary-fg",
        className,
      )}
    >
      {count > 99 ? "99+" : count}
    </span>
  );
}

/** Colored status dot with optional pulse. */
export function StatusDot({ tone, pulse, className }: { tone: "success" | "pending" | "danger" | "neutral" | "primary"; pulse?: boolean; className?: string }) {
  const color = {
    success: "bg-success",
    pending: "bg-pending",
    danger: "bg-danger",
    neutral: "bg-fg-faint",
    primary: "bg-primary",
  }[tone];
  return (
    <span className={cn("relative inline-flex size-2 shrink-0", className)} aria-hidden>
      {pulse ? <span className={cn("absolute inset-0 rounded-full opacity-60 animate-pulse-dot", color)} /> : null}
      <span className={cn("relative inline-flex size-2 rounded-full", color)} />
    </span>
  );
}

// ---------------------------------------------------------------------------------------------
// TagChip
// ---------------------------------------------------------------------------------------------

export interface TagChipProps {
  name: string;
  /** Tag color (hex). */
  color: string;
  size?: "sm" | "md";
  /** Shows a remove button. */
  onRemove?: () => void;
  removeLabel?: string;
  onClick?: () => void;
  className?: string;
}

/** Colored tag pill. The color is used for a dot and a soft tint, keeping text readable in both themes. */
export function TagChip({ name, color, size = "md", onRemove, removeLabel, onClick, className }: TagChipProps) {
  const Comp = onClick ? "button" : "span";
  return (
    <Comp
      type={onClick ? "button" : undefined}
      onClick={onClick}
      className={cn(
        "inline-flex max-w-full shrink-0 items-center gap-1 rounded-full border font-medium whitespace-nowrap text-fg-muted",
        size === "sm" ? "h-[18px] px-1.5 text-2xs" : "h-[22px] px-2 text-xs",
        onClick && "hover:text-fg",
        className,
      )}
      style={{
        backgroundColor: `color-mix(in srgb, ${color} 12%, transparent)`,
        borderColor: `color-mix(in srgb, ${color} 30%, transparent)`,
      }}
    >
      <span className="size-1.5 shrink-0 rounded-full" style={{ backgroundColor: color }} aria-hidden />
      <span className="truncate">{name}</span>
      {onRemove ? (
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onRemove();
          }}
          aria-label={removeLabel ?? `Rimuovi ${name}`}
          className="-mr-1 flex size-4 items-center justify-center rounded-full text-fg-subtle hover:bg-surface-hover hover:text-fg"
        >
          <X className="size-3" />
        </button>
      ) : null}
    </Comp>
  );
}

/** Inline list of tag chips resolved from ids; unknown ids are skipped. Shows "+N" past `max`. */
export function TagList({
  ids,
  tags,
  max = 4,
  size = "sm",
  className,
}: {
  ids: string[];
  tags: { id: string; name: string; color: string }[] | undefined;
  max?: number;
  size?: "sm" | "md";
  className?: string;
}) {
  const resolved = ids.map((id) => tags?.find((t) => t.id === id)).filter((t): t is { id: string; name: string; color: string } => !!t);
  if (resolved.length === 0) return null;
  const shown = resolved.slice(0, max);
  const rest = resolved.length - shown.length;
  return (
    <span className={cn("inline-flex min-w-0 flex-wrap items-center gap-1", className)}>
      {shown.map((t) => (
        <TagChip key={t.id} name={t.name} color={t.color} size={size} />
      ))}
      {rest > 0 ? (
        <span className="text-2xs text-fg-subtle" title={resolved.slice(max).map((t) => t.name).join(", ")}>
          +{rest}
        </span>
      ) : null}
    </span>
  );
}
