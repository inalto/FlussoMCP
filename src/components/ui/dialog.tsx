import { useRef, useState, type ReactNode } from "react";
import { AlertDialog as AD, Dialog as D } from "radix-ui";
import { AlertTriangle, X } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { Button } from "./button";

const overlayClass =
  "fixed inset-0 z-40 bg-overlay backdrop-blur-[1.5px] data-[state=open]:animate-fade-in data-[state=closed]:animate-fade-out";

const sizes = {
  sm: "w-[min(420px,calc(100vw-32px))]",
  md: "w-[min(540px,calc(100vw-32px))]",
  lg: "w-[min(760px,calc(100vw-32px))]",
  xl: "w-[min(1040px,calc(100vw-32px))]",
};

export interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  /** Icon shown before the title. */
  icon?: ReactNode;
  size?: keyof typeof sizes;
  /** Footer (buttons), right aligned. */
  footer?: ReactNode;
  /** Left side of the footer (hints, secondary info). */
  footerStart?: ReactNode;
  children?: ReactNode;
  /** Remove body padding (for full-bleed content). */
  flush?: boolean;
  className?: string;
  /** Prevent closing when clicking outside (forms with unsaved input). */
  dismissOnOutside?: boolean;
  /** `false` hides the close button and ignores Escape / outside clicks (work that must not
   *  be interrupted, e.g. an update being installed). Default true. */
  closable?: boolean;
  /** Where focus starts: `"field"` (default) = the first field of the body, else Radix's
   *  default (the first button); `"dialog"` = the dialog itself, so a stray key press (Space /
   *  Enter) of a dialog that opened by itself activates nothing. */
  initialFocus?: "field" | "dialog";
}

/** Modal dialog with title, scrollable body and footer. */
export function Dialog({
  open,
  onOpenChange,
  title,
  description,
  icon,
  size = "md",
  footer,
  footerStart,
  children,
  flush,
  className,
  dismissOnOutside = true,
  closable = true,
  initialFocus = "field",
}: DialogProps) {
  const { t } = useT();
  const bodyRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  return (
    <D.Root open={open} onOpenChange={onOpenChange}>
      <D.Portal>
        <D.Overlay className={overlayClass} />
        <D.Content
          ref={contentRef}
          tabIndex={-1}
          onOpenAutoFocus={(e) => {
            if (initialFocus === "dialog") {
              e.preventDefault();
              contentRef.current?.focus();
              return;
            }
            // Start where the dialog says (`data-autofocus`, also on a footer button), else in
            // the first field of the body, rather than on the close button.
            const target =
              contentRef.current?.querySelector<HTMLElement>("[data-autofocus]:not(:disabled)") ??
              bodyRef.current?.querySelector<HTMLElement>("[autofocus], input:not([type=hidden]), textarea, select");
            if (target) {
              e.preventDefault();
              target.focus();
            }
          }}
          onPointerDownOutside={dismissOnOutside && closable ? undefined : (e) => e.preventDefault()}
          onInteractOutside={closable ? undefined : (e) => e.preventDefault()}
          onEscapeKeyDown={closable ? undefined : (e) => e.preventDefault()}
          className={cn(
            "fixed top-1/2 left-1/2 z-50 flex max-h-[calc(100vh-48px)] -translate-x-1/2 -translate-y-1/2 flex-col",
            "rounded-xl border border-border bg-surface shadow-lg data-[state=open]:animate-pop-in data-[state=closed]:animate-pop-out focus:outline-none",
            sizes[size],
            className,
          )}
        >
          <div className="flex items-start gap-3 border-b border-border px-5 pt-4 pb-3.5">
            {icon ? <span className="mt-0.5 text-fg-muted [&_svg]:size-[18px]">{icon}</span> : null}
            <div className="min-w-0 flex-1">
              <D.Title className="font-display text-lg font-bold text-fg">{title}</D.Title>
              {description ? <D.Description className="mt-0.5 text-sm text-fg-subtle">{description}</D.Description> : <D.Description className="sr-only">{typeof title === "string" ? title : ""}</D.Description>}
            </div>
            {closable ? (
              <D.Close asChild>
                <button
                  type="button"
                  aria-label={t("common.close")}
                  className="-mr-1.5 flex size-7 items-center justify-center rounded-md text-fg-subtle hover:bg-surface-hover hover:text-fg"
                >
                  <X className="size-4" />
                </button>
              </D.Close>
            ) : null}
          </div>
          <div ref={bodyRef} className={cn("min-h-0 flex-1 overflow-y-auto", !flush && "px-5 py-4")}>{children}</div>
          {footer || footerStart ? (
            <div className="flex items-center gap-2 border-t border-border bg-surface-2 px-5 py-3 rounded-b-xl">
              <div className="min-w-0 flex-1 text-sm text-fg-subtle">{footerStart}</div>
              {footer}
            </div>
          ) : null}
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}

export interface ConfirmDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  /** Confirm button label, e.g. "Elimina". */
  confirmLabel: string;
  cancelLabel?: string;
  /** Destructive styling (red button, warning icon). Default true. */
  destructive?: boolean;
  /** Called on confirm; the dialog stays open with a spinner while the promise runs. */
  onConfirm: () => void | Promise<unknown>;
  children?: ReactNode;
}

/** AlertDialog for confirmations (destructive by default). Focus starts on Cancel. */
export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  confirmLabel,
  cancelLabel,
  destructive = true,
  onConfirm,
  children,
}: ConfirmDialogProps) {
  const { t } = useT();
  const [busy, setBusy] = useState(false);
  const confirm = async () => {
    setBusy(true);
    try {
      await onConfirm();
      onOpenChange(false);
    } catch {
      // The caller reports the error (toast); keep the dialog open.
    } finally {
      setBusy(false);
    }
  };
  return (
    <AD.Root open={open} onOpenChange={onOpenChange}>
      <AD.Portal>
        <AD.Overlay className={overlayClass} />
        <AD.Content
          className={cn(
            "fixed top-1/2 left-1/2 z-50 -translate-x-1/2 -translate-y-1/2 rounded-xl border border-border bg-surface p-5 shadow-lg",
            "data-[state=open]:animate-pop-in data-[state=closed]:animate-pop-out",
            sizes.sm,
          )}
        >
          <div className="flex gap-3.5">
            {destructive ? (
              <span className="flex size-9 shrink-0 items-center justify-center rounded-full bg-danger-soft text-danger">
                <AlertTriangle className="size-[18px]" />
              </span>
            ) : null}
            <div className="min-w-0 flex-1">
              <AD.Title className="font-display text-lg font-bold text-fg">{title}</AD.Title>
              {description ? (
                <AD.Description className="mt-1.5 text-base text-fg-muted">{description}</AD.Description>
              ) : (
                <AD.Description className="sr-only">{typeof title === "string" ? title : ""}</AD.Description>
              )}
              {children ? <div className="mt-3">{children}</div> : null}
            </div>
          </div>
          <div className="mt-5 flex justify-end gap-2">
            <AD.Cancel asChild>
              <Button variant="secondary">{cancelLabel ?? t("common.cancel")}</Button>
            </AD.Cancel>
            <Button
              variant={destructive ? "danger" : "primary"}
              loading={busy}
              onClick={(e) => {
                e.preventDefault();
                void confirm();
              }}
            >
              {confirmLabel}
            </Button>
          </div>
        </AD.Content>
      </AD.Portal>
    </AD.Root>
  );
}

export interface SheetProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: ReactNode;
  description?: ReactNode;
  footer?: ReactNode;
  children?: ReactNode;
  /** Width in px (default 440). */
  width?: number;
}

/** Side drawer from the right, for detail panels and long forms. */
export function Sheet({ open, onOpenChange, title, description, footer, children, width = 440 }: SheetProps) {
  const { t } = useT();
  return (
    <D.Root open={open} onOpenChange={onOpenChange}>
      <D.Portal>
        <D.Overlay className={overlayClass} />
        <D.Content
          style={{ width: `min(${width}px, calc(100vw - 48px))` }}
          className="fixed top-0 right-0 bottom-0 z-50 flex flex-col border-l border-border bg-surface shadow-lg data-[state=open]:animate-slide-in-right data-[state=closed]:animate-slide-out-right"
        >
          <div className="flex items-start gap-3 border-b border-border px-5 pt-4 pb-3.5">
            <div className="min-w-0 flex-1">
              <D.Title className="font-display text-lg font-bold text-fg">{title}</D.Title>
              {description ? (
                <D.Description className="mt-0.5 text-sm text-fg-subtle">{description}</D.Description>
              ) : (
                <D.Description className="sr-only">{typeof title === "string" ? title : ""}</D.Description>
              )}
            </div>
            <D.Close asChild>
              <button
                type="button"
                aria-label={t("common.close")}
                className="-mr-1.5 flex size-7 items-center justify-center rounded-md text-fg-subtle hover:bg-surface-hover hover:text-fg"
              >
                <X className="size-4" />
              </button>
            </D.Close>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">{children}</div>
          {footer ? <div className="flex justify-end gap-2 border-t border-border bg-surface-2 px-5 py-3">{footer}</div> : null}
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}
