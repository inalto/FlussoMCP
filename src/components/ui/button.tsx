import { forwardRef, type ButtonHTMLAttributes, type ReactNode } from "react";
import { Slot } from "radix-ui";
import { cn } from "@/lib/cn";
import { Spinner } from "./spinner";
import { Kbd } from "./kbd";
import { Tooltip } from "./tooltip";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger" | "danger-soft" | "pending" | "link";
export type ButtonSize = "xs" | "sm" | "md" | "lg";

const variants: Record<ButtonVariant, string> = {
  primary:
    "bg-primary text-primary-fg shadow-xs hover:bg-primary-hover active:bg-primary-active disabled:bg-primary/50 border border-transparent",
  secondary:
    "bg-surface text-fg border border-border-strong shadow-xs hover:bg-surface-hover active:bg-surface-active disabled:text-fg-subtle",
  ghost: "bg-transparent text-fg-muted hover:bg-surface-hover hover:text-fg active:bg-surface-active border border-transparent",
  danger: "bg-danger text-white shadow-xs hover:bg-danger-hover border border-transparent disabled:bg-danger/50 dark:text-[#2a0a0a]",
  "danger-soft": "bg-danger-soft text-danger-fg hover:bg-danger/20 border border-transparent",
  pending: "bg-pending text-[#3d2400] shadow-xs hover:brightness-105 border border-transparent",
  link: "bg-transparent text-primary hover:underline underline-offset-2 border border-transparent px-0! h-auto!",
};

const sizes: Record<ButtonSize, string> = {
  xs: "h-6 px-2 text-xs gap-1 rounded-sm",
  sm: "h-7 px-2.5 text-sm gap-1.5 rounded-md",
  md: "h-8 px-3 text-base gap-2 rounded-md",
  lg: "h-10 px-4 text-md gap-2 rounded-lg",
};

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  /** Shows a spinner and disables the button. */
  loading?: boolean;
  /** Icon element before the label (e.g. `<Check />`). */
  icon?: ReactNode;
  /** Icon element after the label. */
  iconRight?: ReactNode;
  /** Keyboard hint rendered inside the button, e.g. "A" or "⇧A". */
  shortcut?: string;
  /** Render as the child element (e.g. an <a>). */
  asChild?: boolean;
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  { variant = "secondary", size = "md", loading, icon, iconRight, shortcut, asChild, className, children, disabled, type, ...props },
  ref,
) {
  const Comp = asChild ? Slot.Root : "button";
  return (
    <Comp
      ref={ref}
      type={asChild ? undefined : (type ?? "button")}
      disabled={disabled || loading}
      aria-busy={loading || undefined}
      className={cn(
        "inline-flex shrink-0 items-center justify-center font-medium whitespace-nowrap select-none",
        "transition-[background-color,color,box-shadow,filter] duration-(--duration-fast)",
        "disabled:pointer-events-none disabled:opacity-60",
        "[&_svg]:size-[1.1em] [&_svg]:shrink-0",
        variants[variant],
        sizes[size],
        className,
      )}
      {...props}
    >
      {asChild ? (
        children
      ) : (
        <>
          {loading ? <Spinner className="size-[1.05em]" /> : icon}
          {children}
          {iconRight}
          {shortcut ? (
            <Kbd
              className={cn(
                "ml-0.5",
                variant === "primary" && "border-white/25 bg-white/15 text-primary-fg dark:border-black/15 dark:bg-black/10",
                variant === "danger" && "border-white/25 bg-white/15 text-white dark:text-[#2a0a0a]",
                variant === "pending" && "border-black/15 bg-black/5 text-[#3d2400]",
              )}
            >
              {shortcut}
            </Kbd>
          ) : null}
        </>
      )}
    </Comp>
  );
});

export interface IconButtonProps extends Omit<ButtonProps, "icon" | "iconRight" | "children" | "shortcut"> {
  /** Accessible name, also shown as tooltip. */
  label: string;
  icon: ReactNode;
  /** Shortcut shown in the tooltip. */
  shortcut?: string;
  tooltipSide?: "top" | "right" | "bottom" | "left";
  /** Hide the tooltip (label still used for screen readers). */
  noTooltip?: boolean;
}

const iconSizes: Record<ButtonSize, string> = {
  xs: "size-6 px-0",
  sm: "size-7 px-0",
  md: "size-8 px-0",
  lg: "size-10 px-0",
};

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(function IconButton(
  { label, icon, shortcut, size = "md", variant = "ghost", className, tooltipSide, noTooltip, ...props },
  ref,
) {
  const button = (
    <Button ref={ref} aria-label={label} size={size} variant={variant} className={cn(iconSizes[size], className)} {...props}>
      {icon}
    </Button>
  );
  if (noTooltip) return button;
  return (
    <Tooltip content={label} shortcut={shortcut} side={tooltipSide}>
      {button}
    </Tooltip>
  );
});
