import type { HTMLAttributes } from "react";
import { cn } from "@/lib/cn";
import { isMac } from "@/lib/hooks";

/** Keyboard key hint. `mod` is rendered as ⌘ on macOS and Ctrl elsewhere. */
export function Kbd({ className, children, ...props }: HTMLAttributes<HTMLElement>) {
  return (
    <kbd
      className={cn(
        "inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-xs border border-border-strong bg-surface-2 px-1",
        "font-sans text-2xs font-medium leading-none text-fg-subtle tabular",
        className,
      )}
      {...props}
    >
      {children}
    </kbd>
  );
}

/** Human label of a modifier shortcut, e.g. modKey("K") -> "Ctrl K" / "⌘K". */
export function modKey(key: string): string {
  return isMac ? `⌘${key}` : `Ctrl ${key}`;
}

/** Renders "mod+k" style combos as separate keys. */
export function KbdCombo({ combo, className }: { combo: string; className?: string }) {
  const parts = combo.split("+").map((p) => {
    const l = p.toLowerCase();
    if (l === "mod") return isMac ? "⌘" : "Ctrl";
    if (l === "shift") return "⇧";
    if (l === "alt") return isMac ? "⌥" : "Alt";
    if (l === "escape") return "Esc";
    if (l === "enter") return "↵";
    return p.length === 1 ? p.toUpperCase() : p;
  });
  return (
    <span className={cn("inline-flex items-center gap-0.5", className)}>
      {parts.map((p, i) => (
        <Kbd key={i}>{p}</Kbd>
      ))}
    </span>
  );
}
