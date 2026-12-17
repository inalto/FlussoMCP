import { useEffect, useRef, useState, type HTMLAttributes, type ReactNode } from "react";
import { AlertCircle, Check, Copy } from "lucide-react";
import { cn } from "@/lib/cn";
import { copyText } from "@/lib/clipboard";
import { useT } from "@/i18n";
import { Button } from "./button";
import { Tooltip } from "./tooltip";
import { toast } from "./toast";

// ---------------------------------------------------------------------------------------------
// Skeleton
// ---------------------------------------------------------------------------------------------

export function Skeleton({ className, ...props }: HTMLAttributes<HTMLDivElement>) {
  return <div aria-hidden className={cn("animate-shimmer rounded-md bg-surface-active", className)} {...props} />;
}

// ---------------------------------------------------------------------------------------------
// EmptyState / ErrorState
// ---------------------------------------------------------------------------------------------

export interface EmptyStateProps {
  icon?: ReactNode;
  title: ReactNode;
  description?: ReactNode;
  /** Buttons / links. */
  actions?: ReactNode;
  /** Extra content under the actions (tips, shortcuts). */
  children?: ReactNode;
  size?: "sm" | "md";
  className?: string;
}

export function EmptyState({ icon, title, description, actions, children, size = "md", className }: EmptyStateProps) {
  return (
    <div className={cn("flex flex-col items-center justify-center px-6 text-center", size === "md" ? "py-14" : "py-8", className)}>
      {icon ? (
        <div
          className={cn(
            "mb-4 flex items-center justify-center rounded-2xl bg-primary-soft text-primary",
            size === "md" ? "size-14 [&_svg]:size-7" : "size-10 [&_svg]:size-5",
          )}
        >
          {icon}
        </div>
      ) : null}
      <h3 className={cn("font-display font-bold text-fg", size === "md" ? "text-xl" : "text-md")}>{title}</h3>
      {description ? <p className="mt-1.5 max-w-sm text-base text-balance text-fg-subtle">{description}</p> : null}
      {actions ? <div className="mt-5 flex flex-wrap items-center justify-center gap-2">{actions}</div> : null}
      {children ? <div className="mt-6">{children}</div> : null}
    </div>
  );
}

export function ErrorState({ error, onRetry, className }: { error: unknown; onRetry?: () => void; className?: string }) {
  const { t } = useT();
  const message = typeof error === "object" && error && "message" in error ? String((error as { message: unknown }).message) : String(error);
  return (
    <div className={cn("flex flex-col items-center justify-center px-6 py-12 text-center", className)} role="alert">
      <div className="mb-3 flex size-10 items-center justify-center rounded-full bg-danger-soft text-danger">
        <AlertCircle className="size-5" />
      </div>
      <h3 className="font-display text-md font-bold text-fg">{t("common.loadError")}</h3>
      <p className="mt-1 max-w-md text-sm break-words text-fg-subtle selectable">{message}</p>
      {onRetry ? (
        <Button className="mt-4" size="sm" onClick={onRetry}>
          {t("common.retry")}
        </Button>
      ) : null}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// CopyButton / CodeBlock
// ---------------------------------------------------------------------------------------------

export interface CopyButtonProps {
  value: string;
  /** Visible label; without it an icon-only button is rendered. */
  label?: string;
  size?: "xs" | "sm" | "md";
  variant?: "ghost" | "secondary" | "primary";
  className?: string;
}

export function CopyButton({ value, label, size = "sm", variant = "ghost", className }: CopyButtonProps) {
  const { t } = useT();
  const [copied, setCopied] = useState(false);
  const timer = useRef<number | null>(null);
  useEffect(() => () => {
    if (timer.current) window.clearTimeout(timer.current);
  }, []);
  const onCopy = async () => {
    try {
      await copyText(value);
      setCopied(true);
      if (timer.current) window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setCopied(false), 1600);
    } catch {
      toast.error(t("common.copyFailed"));
    }
  };
  const icon = copied ? <Check className="text-success" /> : <Copy />;
  const text = copied ? t("common.copied") : (label ?? t("common.copy"));
  if (!label) {
    return (
      <Tooltip content={text}>
        <Button
          size={size}
          variant={variant}
          aria-label={text}
          onClick={onCopy}
          className={cn(size === "xs" ? "size-6" : size === "sm" ? "size-7" : "size-8", "px-0", className)}
        >
          {icon}
        </Button>
      </Tooltip>
    );
  }
  return (
    <Button size={size} variant={variant} icon={icon} onClick={onCopy} className={className}>
      {text}
    </Button>
  );
}

export interface CodeBlockProps {
  code: string;
  /** Small caption above (e.g. file name, "JSON"). */
  label?: ReactNode;
  copy?: boolean;
  /** Max height before scrolling (px). */
  maxHeight?: number;
  wrap?: boolean;
  className?: string;
}

export function CodeBlock({ code, label, copy = true, maxHeight = 360, wrap = false, className }: CodeBlockProps) {
  return (
    <div className={cn("group relative overflow-hidden rounded-lg border border-border bg-surface-2", className)}>
      {label ? (
        <div className="flex h-8 items-center justify-between border-b border-border pr-1 pl-3 text-xs font-medium text-fg-subtle">
          <span className="truncate">{label}</span>
          {copy ? <CopyButton value={code} size="xs" /> : null}
        </div>
      ) : copy ? (
        <div className="absolute top-1.5 right-1.5 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100">
          <CopyButton value={code} size="xs" variant="secondary" />
        </div>
      ) : null}
      <pre
        style={{ maxHeight }}
        className={cn("selectable overflow-auto px-3 py-2.5 font-mono text-sm leading-relaxed text-fg", wrap ? "break-words whitespace-pre-wrap" : "whitespace-pre")}
      >
        <code>{code}</code>
      </pre>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// PageHeader / Card / Section
// ---------------------------------------------------------------------------------------------

export interface PageHeaderProps {
  title: ReactNode;
  description?: ReactNode;
  /** Right side: primary actions. */
  actions?: ReactNode;
  /** Under the title row (tabs, filters). */
  children?: ReactNode;
  className?: string;
}

/** Top of every page. Sticky inside the page scroll container. */
export function PageHeader({ title, description, actions, children, className }: PageHeaderProps) {
  return (
    <header className={cn("shrink-0 border-b border-border bg-bg px-6 pt-5", children ? "pb-0" : "pb-4", className)}>
      <div className="flex min-h-8 items-center gap-4">
        <div className="min-w-0 flex-1">
          <h1 className="truncate font-display text-2xl font-bold text-fg">{title}</h1>
          {description ? <p className="mt-0.5 truncate text-sm text-fg-subtle">{description}</p> : null}
        </div>
        {actions ? <div className="flex shrink-0 items-center gap-2">{actions}</div> : null}
      </div>
      {children ? <div className="mt-3">{children}</div> : null}
    </header>
  );
}

export function Card({ className, ...props }: HTMLAttributes<HTMLDivElement>) {
  return <div className={cn("rounded-xl border border-border bg-surface shadow-xs", className)} {...props} />;
}

export interface SectionProps {
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
  /** Render the body inside a Card. Default true. */
  card?: boolean;
}

/** Titled group of content (settings blocks, detail sections). */
export function Section({ title, description, actions, children, className, card = true }: SectionProps) {
  return (
    <section className={cn("flex flex-col gap-2.5", className)}>
      <div className="flex items-end gap-3">
        <div className="min-w-0 flex-1">
          <h2 className="font-display text-md font-bold text-fg">{title}</h2>
          {description ? <p className="mt-0.5 text-sm text-fg-subtle">{description}</p> : null}
        </div>
        {actions ? <div className="flex shrink-0 items-center gap-2">{actions}</div> : null}
      </div>
      {card ? <Card className="p-4">{children}</Card> : children}
    </section>
  );
}

// ---------------------------------------------------------------------------------------------
// FormField
// ---------------------------------------------------------------------------------------------

export interface FormFieldProps {
  label: ReactNode;
  /** id of the control, links the <label>. */
  htmlFor?: string;
  /** Help text under the control (hidden when there is an error). */
  hint?: ReactNode;
  /** Inline validation message; marks the field invalid. */
  error?: ReactNode;
  required?: boolean;
  /** Right side of the label row (e.g. a link). */
  aside?: ReactNode;
  children: ReactNode;
  className?: string;
}

export function FormField({ label, htmlFor, hint, error, required, aside, children, className }: FormFieldProps) {
  return (
    <div className={cn("flex flex-col gap-1.5", className)}>
      <div className="flex items-center gap-2">
        <label htmlFor={htmlFor} className="text-sm font-medium text-fg-muted">
          {label}
          {required ? <span className="ml-0.5 text-danger-fg" aria-hidden>*</span> : null}
        </label>
        {aside ? <div className="ml-auto text-sm">{aside}</div> : null}
      </div>
      {children}
      {error ? (
        <p role="alert" className="flex items-center gap-1 text-sm text-danger-fg">
          <AlertCircle className="size-3.5 shrink-0" />
          {error}
        </p>
      ) : hint ? (
        <p className="text-sm text-fg-subtle">{hint}</p>
      ) : null}
    </div>
  );
}
