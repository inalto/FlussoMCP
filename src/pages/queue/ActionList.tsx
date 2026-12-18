import { useEffect, useRef, useState } from "react";
import { AlertOctagon, Ban, CheckCheck, KeyRound, X } from "lucide-react";
import { isPermanentDelete } from "@/lib/rules";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { useNow } from "@/lib/hooks";
import { formatDateTime, formatRelativeShort } from "@/lib/format";
import { toolMeta, familyTileClass } from "@/lib/tools";
import type { Action, ActionStatus } from "@/lib/api/types";
import { Badge, Button, Checkbox, Skeleton, Spinner, type BadgeTone } from "@/components/ui";

export const STATUS_TONE: Record<ActionStatus, BadgeTone> = {
  pending: "pending",
  approved: "info",
  executing: "info",
  done: "success",
  failed: "danger",
  rejected: "neutral",
  expired: "neutral",
  cancelled: "neutral",
};

export function StatusBadge({ status, size = "sm" }: { status: ActionStatus; size?: "sm" | "md" }) {
  const { t } = useT();
  return (
    <Badge tone={STATUS_TONE[status]} size={size} icon={status === "executing" || status === "approved" ? <Spinner className="size-2.5" /> : undefined} dot={status !== "executing" && status !== "approved"}>
      {t(`status.${status}`)}
    </Badge>
  );
}

export function ActionIcon({ tool, size = "md", className }: { tool: string; size?: "sm" | "md" | "lg"; className?: string }) {
  const meta = toolMeta(tool);
  const Icon = meta.icon;
  return (
    <span
      className={cn(
        "flex shrink-0 items-center justify-center rounded-lg",
        size === "sm" ? "size-7 [&_svg]:size-3.5" : size === "md" ? "size-8 [&_svg]:size-4" : "size-10 [&_svg]:size-5",
        familyTileClass(meta.family, meta.destructive),
        className,
      )}
      aria-hidden
    >
      <Icon strokeWidth={2} />
    </span>
  );
}

interface ActionListProps {
  items: Action[];
  focusedId: string | null;
  checked: Set<string>;
  onFocus: (id: string) => void;
  onToggleCheck: (id: string) => void;
  /** Show status badges (history). */
  history: boolean;
  /** Items selectable for bulk (pending only). */
  selectable: boolean;
  loadMore?: { hasMore: boolean; loading: boolean; onLoad: () => void };
}

export function ActionList({ items, focusedId, checked, onFocus, onToggleCheck, history, selectable, loadMore }: ActionListProps) {
  const { t } = useT();
  const listRef = useRef<HTMLDivElement>(null);
  // Remember ids already shown: new arrivals get a brief highlight.
  const seen = useRef<Set<string> | null>(null);
  const [fresh, setFresh] = useState<Set<string>>(() => new Set());
  useEffect(() => {
    if (seen.current === null) {
      seen.current = new Set(items.map((a) => a.id));
      return;
    }
    const added = items.filter((a) => !seen.current?.has(a.id)).map((a) => a.id);
    added.forEach((id) => seen.current?.add(id));
    if (added.length === 0) return;
    setFresh((cur) => new Set([...cur, ...added]));
    // Not cleared on re-run: each batch of arrivals removes its own highlight.
    window.setTimeout(() => setFresh((cur) => new Set([...cur].filter((id) => !added.includes(id)))), 1800);
  }, [items]);

  // Keep the focused row visible when moving with J/K.
  useEffect(() => {
    if (!focusedId) return;
    const el = listRef.current?.querySelector<HTMLElement>(`[data-id="${CSS.escape(focusedId)}"]`);
    el?.scrollIntoView({ block: "nearest" });
  }, [focusedId]);

  const anyChecked = checked.size > 0;

  return (
    <div ref={listRef} role="listbox" aria-label={t("queue.listLabel")} aria-multiselectable={selectable} className="flex flex-col">
      {items.map((a) => (
        <ActionRow
          key={a.id}
          action={a}
          focused={a.id === focusedId}
          checked={checked.has(a.id)}
          showCheckbox={selectable && anyChecked}
          selectable={selectable && a.status === "pending"}
          history={history}
          fresh={fresh.has(a.id)}
          onFocus={() => onFocus(a.id)}
          onToggleCheck={() => onToggleCheck(a.id)}
        />
      ))}
      {loadMore?.hasMore ? (
        <div className="p-3">
          <Button size="sm" variant="ghost" className="w-full" loading={loadMore.loading} onClick={loadMore.onLoad}>
            {t("queue.loadMore")}
          </Button>
        </div>
      ) : null}
    </div>
  );
}

function ActionRow({
  action,
  focused,
  checked,
  showCheckbox,
  selectable,
  history,
  fresh,
  onFocus,
  onToggleCheck,
}: {
  action: Action;
  focused: boolean;
  checked: boolean;
  showCheckbox: boolean;
  selectable: boolean;
  history: boolean;
  fresh: boolean;
  onFocus: () => void;
  onToggleCheck: () => void;
}) {
  const { t, language } = useT();
  const now = useNow(15_000);
  const meta = toolMeta(action.tool);
  const inFlight = action.status === "executing" || action.status === "approved";
  const permanent = isPermanentDelete(action) && !history;
  return (
    <div
      data-id={action.id}
      role="option"
      aria-selected={focused}
      tabIndex={-1}
      onClick={(e) => {
        if (selectable && (e.shiftKey || e.ctrlKey || e.metaKey)) onToggleCheck();
        else onFocus();
      }}
      className={cn(
        "group relative flex cursor-default gap-3 border-b border-border/70 py-3 pr-4 pl-4 transition-colors duration-(--duration-fast)",
        focused ? "bg-surface" : "hover:bg-surface/60",
        permanent && (focused ? "bg-danger-soft" : "bg-danger-soft/60 hover:bg-danger-soft"),
        checked && "bg-primary-soft hover:bg-primary-soft",
        fresh && "animate-highlight",
        inFlight && "opacity-75",
      )}
    >
      {focused || permanent ? <span className={cn("absolute inset-y-0 left-0 w-[3px]", permanent ? "bg-danger" : "bg-primary")} aria-hidden /> : null}
      <div className="relative mt-0.5">
        <ActionIcon tool={action.tool} className={cn(showCheckbox && selectable && "opacity-0")} />
        {selectable ? (
          <span
            className={cn(
              "absolute inset-0 flex items-center justify-center transition-opacity",
              showCheckbox ? "opacity-100" : "opacity-0 group-hover:opacity-100",
            )}
          >
            <Checkbox checked={checked} onCheckedChange={onToggleCheck} stopPropagation aria-label={t("queue.select")} />
          </span>
        ) : null}
      </div>
      <div className="min-w-0 flex-1">
        <div className="flex items-start gap-2">
          <p className={cn("line-clamp-2 min-w-0 flex-1 text-base leading-5 text-fg", focused ? "font-semibold" : "font-medium")}>{action.summary}</p>
          <time
            dateTime={action.created_at}
            title={formatDateTime(action.created_at, language)}
            className="mt-px shrink-0 text-xs text-fg-subtle tabular"
          >
            {formatRelativeShort(action.created_at, now, language)}
          </time>
        </div>
        <div className="mt-1 flex min-w-0 items-center gap-1.5 text-xs text-fg-subtle">
          {history || inFlight ? <StatusBadge status={action.status} /> : null}
          {permanent ? (
            <Badge tone="danger" size="sm" icon={<AlertOctagon />} className="shrink-0">
              {t("operation.permanent")}
            </Badge>
          ) : null}
          {action.api_key_name ? (
            <span className="flex min-w-0 items-center gap-1 truncate">
              <KeyRound className="size-3 shrink-0" />
              <span className="truncate">{action.api_key_name}</span>
            </span>
          ) : null}
          <span className="text-fg-faint">·</span>
          <span className="truncate">{meta.label ? t(meta.label) : action.tool}</span>
          {action.resource_label && !history ? (
            <>
              <span className="text-fg-faint">·</span>
              <span className="truncate">{action.resource_label}</span>
            </>
          ) : null}
        </div>
      </div>
    </div>
  );
}

export function ActionListSkeleton() {
  return (
    <div className="flex flex-col" aria-hidden>
      {Array.from({ length: 6 }, (_, i) => (
        <div key={i} className="flex gap-3 border-b border-border/70 px-4 py-3">
          <Skeleton className="size-8 rounded-lg" />
          <div className="flex flex-1 flex-col gap-2">
            <Skeleton className="h-3.5" style={{ width: `${85 - i * 7}%` }} />
            <Skeleton className="h-3 w-1/2" />
          </div>
        </div>
      ))}
    </div>
  );
}

export function BulkBar({
  count,
  onApprove,
  onReject,
  onClear,
  busy,
}: {
  count: number;
  onApprove: () => void;
  onReject: () => void;
  onClear: () => void;
  busy: boolean;
}) {
  const { t, tn } = useT();
  return (
    <div className="flex items-center gap-2 border-b border-primary/30 bg-primary-soft px-3 py-2 animate-fade-in" role="toolbar" aria-label={t("queue.bulk.label")}>
      <button
        type="button"
        onClick={onClear}
        aria-label={t("queue.bulk.clear")}
        title={t("queue.bulk.clear")}
        className="flex size-6 items-center justify-center rounded-md text-primary-soft-fg hover:bg-primary/15"
      >
        <X className="size-3.5" />
      </button>
      <span className="flex-1 truncate text-sm font-semibold text-primary-soft-fg">{tn("queue.bulk.count", count)}</span>
      <Button size="sm" variant="danger-soft" icon={<Ban />} onClick={onReject}>
        {t("queue.reject")}
      </Button>
      <Button size="sm" variant="primary" icon={<CheckCheck />} shortcut="⇧A" loading={busy} onClick={onApprove}>
        {t("queue.approve")}
      </Button>
    </div>
  );
}
