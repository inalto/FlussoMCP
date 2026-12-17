import { useSyncExternalStore, type ReactNode } from "react";
import { Toast as T } from "radix-ui";
import { AlertTriangle, CheckCircle2, Info, X, XCircle } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";

export type ToastTone = "neutral" | "success" | "danger" | "warning" | "info";

export interface ToastAction {
  label: string;
  onClick: () => void;
}

export interface ToastOptions {
  title: ReactNode;
  description?: ReactNode;
  tone?: ToastTone;
  /** Button in the toast, e.g. Undo. */
  action?: ToastAction;
  /** ms; default 4500 (7000 with an action, 8000 for errors). */
  duration?: number;
  /** Replace an existing toast with the same id. */
  id?: string;
}

interface ToastItem extends ToastOptions {
  id: string;
  open: boolean;
}

let items: ToastItem[] = [];
const subs = new Set<() => void>();
const notify = () => subs.forEach((fn) => fn());
let seq = 0;

/** Show a toast from anywhere. Returns its id. */
export function toast(options: ToastOptions): string {
  seq += 1;
  const id = options.id ?? `t${seq}`;
  const next: ToastItem = { ...options, id, open: true };
  items = items.some((t) => t.id === id) ? items.map((t) => (t.id === id ? next : t)) : [...items, next].slice(-4);
  notify();
  return id;
}

toast.success = (title: ReactNode, options?: Omit<ToastOptions, "title" | "tone">) => toast({ ...options, title, tone: "success" });
toast.error = (title: ReactNode, options?: Omit<ToastOptions, "title" | "tone">) => toast({ ...options, title, tone: "danger" });
toast.info = (title: ReactNode, options?: Omit<ToastOptions, "title" | "tone">) => toast({ ...options, title, tone: "info" });
toast.dismiss = (id: string) => {
  items = items.map((t) => (t.id === id ? { ...t, open: false } : t));
  notify();
};

function remove(id: string) {
  items = items.filter((t) => t.id !== id);
  notify();
}

const icons: Record<ToastTone, ReactNode> = {
  neutral: null,
  success: <CheckCircle2 className="text-success" />,
  danger: <XCircle className="text-danger" />,
  warning: <AlertTriangle className="text-pending" />,
  info: <Info className="text-info" />,
};

/** Mount once (App). */
export function Toaster() {
  const { t } = useT();
  const list = useSyncExternalStore(
    (fn) => {
      subs.add(fn);
      return () => subs.delete(fn);
    },
    () => items,
  );
  return (
    <T.Provider swipeDirection="right" label={t("common.notifications")}>
      {list.map((item) => {
        const tone = item.tone ?? "neutral";
        const duration = item.duration ?? (item.action ? 7000 : tone === "danger" ? 8000 : 4500);
        return (
          <T.Root
            key={item.id}
            open={item.open}
            duration={duration}
            onOpenChange={(open) => {
              if (!open) {
                toast.dismiss(item.id);
                window.setTimeout(() => remove(item.id), 200);
              }
            }}
            className={cn(
              "group pointer-events-auto flex w-full items-start gap-3 rounded-lg border border-border bg-surface p-3 pr-2 shadow-lg",
              "data-[state=open]:animate-slide-up data-[state=closed]:animate-fade-out",
              "data-[swipe=move]:translate-x-(--radix-toast-swipe-move-x) data-[swipe=end]:animate-slide-out-right",
            )}
          >
            {icons[tone] ? <span className="mt-px [&_svg]:size-[18px]">{icons[tone]}</span> : null}
            <div className="min-w-0 flex-1">
              <T.Title className="text-base font-medium text-fg">{item.title}</T.Title>
              {item.description ? <T.Description className="mt-0.5 text-sm break-words text-fg-subtle">{item.description}</T.Description> : null}
            </div>
            {item.action ? (
              <T.Action asChild altText={item.action.label}>
                <button
                  type="button"
                  onClick={item.action.onClick}
                  className="h-7 shrink-0 rounded-md px-2 text-sm font-semibold text-primary hover:bg-primary-soft"
                >
                  {item.action.label}
                </button>
              </T.Action>
            ) : null}
            <T.Close
              aria-label={t("common.close")}
              className="flex size-7 shrink-0 items-center justify-center rounded-md text-fg-subtle opacity-70 hover:bg-surface-hover hover:opacity-100"
            >
              <X className="size-3.5" />
            </T.Close>
          </T.Root>
        );
      })}
      <T.Viewport className="fixed right-4 bottom-4 z-[60] flex w-[min(380px,calc(100vw-32px))] flex-col gap-2 outline-none" />
    </T.Provider>
  );
}
