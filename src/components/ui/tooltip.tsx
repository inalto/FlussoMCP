import type { ReactNode } from "react";
import { Tooltip as T } from "radix-ui";
import { cn } from "@/lib/cn";
import { KbdCombo } from "./kbd";

/** Wrap the app once (done in App). */
export const TooltipProvider = ({ children }: { children: ReactNode }) => (
  <T.Provider delayDuration={450} skipDelayDuration={250}>
    {children}
  </T.Provider>
);

export interface TooltipProps {
  content: ReactNode;
  /** Shortcut combo shown next to the text, e.g. "a", "shift+a", "mod+k". */
  shortcut?: string;
  side?: "top" | "right" | "bottom" | "left";
  align?: "start" | "center" | "end";
  children: ReactNode;
  /** Disable without unmounting the trigger. */
  disabled?: boolean;
  className?: string;
}

/** Tooltip around a single focusable child. */
export function Tooltip({ content, shortcut, side = "top", align = "center", children, disabled, className }: TooltipProps) {
  if (disabled || (!content && !shortcut)) return <>{children}</>;
  return (
    <T.Root>
      <T.Trigger asChild>{children}</T.Trigger>
      <T.Portal>
        <T.Content
          side={side}
          align={align}
          sideOffset={6}
          collisionPadding={8}
          className={cn(
            "z-50 flex max-w-xs items-center gap-2 rounded-md bg-fg px-2 py-1 text-xs font-medium text-bg shadow-md",
            "data-[state=delayed-open]:animate-fade-in data-[state=instant-open]:animate-fade-in",
            className,
          )}
        >
          <span>{content}</span>
          {shortcut ? <KbdCombo combo={shortcut} className="[&_kbd]:border-white/20 [&_kbd]:bg-white/10 [&_kbd]:text-bg dark:[&_kbd]:border-black/20 dark:[&_kbd]:bg-black/10" /> : null}
        </T.Content>
      </T.Portal>
    </T.Root>
  );
}
