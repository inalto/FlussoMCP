import { useEffect, useMemo, useRef, useState } from "react";
import { CheckCheck, Filter, Inbox, KeyRound, Plug, SearchX } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { useDebounced, useHotkey } from "@/lib/hooks";
import { navigate, useRoute } from "@/lib/router";
import {
  useAction,
  useActionCounts,
  useActions,
  useApiKeys,
  useGuidelines,
  useInfiniteActions,
  useSettings,
  useTags,
  useTools,
} from "@/lib/api/hooks";
import type { Action, ActionFilter, ActionStatus } from "@/lib/api/types";
import { BrandMark } from "@/components/shell/brand";
import { Button, ConfirmDialog, EmptyState, ErrorState, KbdCombo, SearchInput, Select, Tabs } from "@/components/ui";
import { isPermanentDelete } from "@/lib/rules";
import { ActionList, ActionListSkeleton, BulkBar } from "./ActionList";
import { ActionDetail, ActionDetailSkeleton } from "./ActionDetail";
import { AutoApproveBanner, AutoApproveControl, PauseButton, PausedBanner } from "./QueueHeader";
import { RejectDialog } from "./RejectDialog";
import { EditApproveDialog } from "./EditApproveDialog";
import { RuleDialog } from "./RuleDialog";
import { useQueueActions } from "./useQueueActions";

type QueueTab = "pending" | "history";
type HistoryStatus = "all" | "done" | "failed" | "rejected" | "expired" | "cancelled";

const ALL = "__all";
const PENDING_STATUSES: ActionStatus[] = ["pending", "approved", "executing"];
const HISTORY_STATUSES: ActionStatus[] = ["done", "failed", "rejected", "expired", "cancelled"];

export default function QueuePage() {
  const { t } = useT();
  const route = useRoute();
  const routeTab = route.params.get("tab") === "history" ? "history" : "pending";
  const routeId = route.params.get("id");

  const [tab, setTab] = useState<QueueTab>(routeTab);
  const [focusedId, setFocusedId] = useState<string | null>(routeId);
  const [checked, setChecked] = useState<Set<string>>(() => new Set());
  const [search, setSearch] = useState("");
  const [tagId, setTagId] = useState<string>(ALL);
  const [keyId, setKeyId] = useState<string>(ALL);
  const [historyStatus, setHistoryStatus] = useState<HistoryStatus>("all");
  const [rejectFor, setRejectFor] = useState<string[] | null>(null);
  const [editOpen, setEditOpen] = useState(false);
  const [ruleOpen, setRuleOpen] = useState(false);
  // Closing keeps the last content (open: false) so the text stays stable while it animates out.
  const [permanentAsk, setPermanentAsk] = useState<{ open: boolean; ids: string[]; summary: string | null; count?: number } | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  // Links like #/queue?tab=history&id=… (from toasts) drive the view.
  useEffect(() => {
    setTab(routeTab);
    if (routeId) setFocusedId(routeId);
  }, [routeTab, routeId]);

  const debouncedSearch = useDebounced(search, 200);
  const filter: ActionFilter = useMemo(
    () => ({
      statuses: tab === "pending" ? PENDING_STATUSES : historyStatus === "all" ? HISTORY_STATUSES : [historyStatus],
      oldest_first: tab === "pending",
      tag_id: tagId === ALL ? null : tagId,
      api_key_id: keyId === ALL ? null : keyId,
      search: debouncedSearch.trim() || null,
    }),
    [tab, historyStatus, tagId, keyId, debouncedSearch],
  );

  const pendingQuery = useActions({ ...filter, limit: 500 }, { enabled: tab === "pending" });
  const historyQuery = useInfiniteActions(filter, 50, { enabled: tab === "history" });
  const { data: counts } = useActionCounts();
  const { data: tags } = useTags();
  const { data: keys } = useApiKeys();
  const { data: tools } = useTools();
  const { data: guidelines } = useGuidelines();
  const { data: settings } = useSettings();
  const qa = useQueueActions();

  const items: Action[] = useMemo(
    () => (tab === "pending" ? (pendingQuery.data?.items ?? []) : (historyQuery.data?.pages.flatMap((p) => p.items) ?? [])),
    [tab, pendingQuery.data, historyQuery.data],
  );
  const loading = tab === "pending" ? pendingQuery.isPending : historyQuery.isPending;
  const error = tab === "pending" ? pendingQuery.error : historyQuery.error;
  const refetch = tab === "pending" ? pendingQuery.refetch : historyQuery.refetch;
  const filtersActive = tagId !== ALL || keyId !== ALL || search.trim() !== "" || (tab === "history" && historyStatus !== "all");

  // Keep a valid focus: when the focused item leaves the list, move to the one that took its place.
  const lastIndex = useRef(0);
  const focusedIndex = items.findIndex((a) => a.id === focusedId);
  if (focusedIndex >= 0) lastIndex.current = focusedIndex;
  const fallbackFocus = items.length > 0 ? items[Math.min(lastIndex.current, items.length - 1)].id : null;
  const listHasFocused = focusedIndex >= 0;
  // A focused item not in the list (e.g. opened from a toast link) is fetched on its own.
  const effectiveId = listHasFocused ? focusedId : routeId && focusedId === routeId ? focusedId : fallbackFocus;
  const { data: detailFromQuery, isPending: detailLoading } = useAction(effectiveId && !listHasFocused ? effectiveId : null);
  const focused = items.find((a) => a.id === effectiveId) ?? (detailFromQuery && detailFromQuery.id === effectiveId ? detailFromQuery : null);

  // Drop checks of items that are no longer pending.
  useEffect(() => {
    setChecked((cur) => {
      const valid = new Set([...cur].filter((id) => items.some((a) => a.id === id && a.status === "pending")));
      return valid.size === cur.size ? cur : valid;
    });
  }, [items]);

  const pendingItems = items.filter((a) => a.status === "pending");
  const canAct = (a: Action | null | undefined): a is Action => !!a && a.status === "pending";

  const move = (delta: number) => {
    if (items.length === 0) return;
    const idx = items.findIndex((a) => a.id === effectiveId);
    const next = Math.min(Math.max((idx < 0 ? 0 : idx) + delta, 0), items.length - 1);
    setFocusedId(items[next].id);
  };

  const nextPendingAfter = (id: string): string | null => {
    const idx = items.findIndex((a) => a.id === id);
    const after = items.slice(idx + 1).find((a) => a.status === "pending");
    const before = items.slice(0, Math.max(idx, 0)).reverse().find((a) => a.status === "pending");
    return (after ?? before)?.id ?? null;
  };

  const approveNow = (action: Action) => {
    const next = nextPendingAfter(action.id);
    qa.approve(action);
    if (next) setFocusedId(next);
  };

  // Permanent deletions (no trash, no undo) always go through an explicit confirmation.
  const approveFocused = () => {
    if (!canAct(focused)) return;
    if (isPermanentDelete(focused)) setPermanentAsk({ open: true, ids: [focused.id], summary: focused.summary });
    else approveNow(focused);
  };

  const toggleCheck = (id: string) =>
    setChecked((cur) => {
      const n = new Set(cur);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });

  const approveIds = (ids: string[]) => {
    qa.approveMany(ids);
    setChecked(new Set());
  };

  const approveChecked = () => {
    const ids = [...checked];
    if (ids.length === 0) return;
    const permanent = items.filter((a) => checked.has(a.id) && isPermanentDelete(a));
    if (permanent.length > 0) setPermanentAsk({ open: true, ids, summary: null, count: permanent.length });
    else approveIds(ids);
  };

  const switchTab = (v: QueueTab) => {
    setTab(v);
    setChecked(new Set());
    setFocusedId(null);
    lastIndex.current = 0;
    navigate("queue", v === "history" ? { tab: "history" } : undefined);
  };

  // Keyboard flow (inactive while typing or a dialog is open).
  useHotkey(["j", "arrowdown"], () => move(1));
  useHotkey(["k", "arrowup"], () => move(-1));
  useHotkey("a", approveFocused, { enabled: tab === "pending" });
  useHotkey("r", () => canAct(focused) && setRejectFor([focused.id]), { enabled: tab === "pending" });
  useHotkey("e", () => canAct(focused) && setEditOpen(true), { enabled: tab === "pending" });
  useHotkey("x", () => canAct(focused) && toggleCheck(focused.id), { enabled: tab === "pending" });
  useHotkey("shift+a", approveChecked, { enabled: tab === "pending" });
  useHotkey("mod+a", () => setChecked(new Set(pendingItems.map((a) => a.id))), { enabled: tab === "pending" });
  useHotkey("escape", () => setChecked(new Set()), { enabled: checked.size > 0 });
  useHotkey("/", () => searchRef.current?.focus());

  const activeKeys = keys?.filter((k) => !k.revoked_at) ?? [];
  const noClients = keys !== undefined && activeKeys.length === 0;

  const tagOptions = [{ value: ALL, label: t("queue.filter.anyTag") }, ...(tags ?? []).map((tg) => ({ value: tg.id, label: tg.name, icon: <span className="inline-block size-2 rounded-full" style={{ backgroundColor: tg.color }} /> }))];
  const keyOptions = [{ value: ALL, label: t("queue.filter.anyKey") }, ...(keys ?? []).map((k) => ({ value: k.id, label: k.name }))];
  const statusOptions: { value: HistoryStatus; label: string }[] = [
    { value: "all", label: t("queue.filter.anyStatus") },
    ...(["done", "failed", "rejected", "expired", "cancelled"] as const).map((s) => ({ value: s, label: t(`status.${s}`) })),
  ];

  const pendingCount = counts?.pending ?? 0;
  const historyCount = counts ? counts.done + counts.failed + counts.rejected + counts.expired + counts.cancelled : undefined;
  const waitSeconds = settings?.approval.wait_seconds;

  return (
    <div className="flex h-full min-h-0 flex-col">
      {/* Header */}
      <header className="shrink-0 border-b border-border bg-bg px-6 pt-5">
        <div className="flex items-center gap-3">
          <div className="min-w-0 flex-1">
            <h1 className="font-display text-2xl font-bold text-fg">{t("nav.queue")}</h1>
            <p className="mt-0.5 truncate text-sm text-fg-subtle">
              {pendingCount > 0
                ? t("queue.subtitle.pending", { count: pendingCount, seconds: waitSeconds ?? 30 })
                : t("queue.subtitle.empty")}
            </p>
          </div>
          <AutoApproveControl />
          <PauseButton />
        </div>
        <div className="mt-3 flex items-end gap-3">
          <Tabs
            aria-label={t("queue.tabs")}
            value={tab}
            onValueChange={switchTab}
            className="border-b-0"
            items={[
              { value: "pending", label: t("queue.tab.pending"), icon: <Inbox />, count: pendingCount, countTone: "pending" },
              { value: "history", label: t("queue.tab.history"), count: historyCount },
            ]}
          />
        </div>
      </header>
      <AutoApproveBanner />
      <PausedBanner />

      {/* Master / detail */}
      <div className="grid min-h-0 flex-1 grid-cols-[clamp(320px,34%,440px)_minmax(0,1fr)]">
        <aside className="flex min-h-0 flex-col border-r border-border bg-bg">
          {/* Filters */}
          <div className="flex shrink-0 flex-col gap-2 border-b border-border p-3">
            <div className="flex items-center gap-2">
              <SearchInput
                ref={searchRef}
                size="sm"
                value={search}
                onValueChange={setSearch}
                placeholder={t("queue.search")}
                aria-label={t("queue.search")}
                clearLabel={t("common.clear")}
                className="min-w-0 flex-1"
              />
              {tab === "history" ? (
                <Select size="sm" aria-label={t("queue.filter.status")} value={historyStatus} onValueChange={setHistoryStatus} options={statusOptions} className="w-[42%] shrink-0" />
              ) : null}
            </div>
            <div className="flex items-center gap-2">
              <Filter className="size-3.5 shrink-0 text-fg-subtle" aria-hidden />
              <Select size="sm" aria-label={t("queue.filter.tag")} value={tagId} onValueChange={setTagId} options={tagOptions} className="min-w-0 flex-1" />
              <Select size="sm" aria-label={t("queue.filter.key")} value={keyId} onValueChange={setKeyId} options={keyOptions} className="min-w-0 flex-1" />
            </div>
          </div>

          {checked.size > 0 ? (
            <BulkBar count={checked.size} busy={qa.busy} onApprove={approveChecked} onReject={() => setRejectFor([...checked])} onClear={() => setChecked(new Set())} />
          ) : null}

          <div className="min-h-0 flex-1 overflow-y-auto">
            {loading ? (
              <ActionListSkeleton />
            ) : error ? (
              <ErrorState error={error} onRetry={() => void refetch()} />
            ) : items.length === 0 ? (
              filtersActive ? (
                <EmptyState
                  size="sm"
                  icon={<SearchX />}
                  title={t("queue.empty.filtered")}
                  description={t("queue.empty.filteredHint")}
                  actions={
                    <Button
                      size="sm"
                      onClick={() => {
                        setSearch("");
                        setTagId(ALL);
                        setKeyId(ALL);
                        setHistoryStatus("all");
                      }}
                    >
                      {t("queue.empty.clearFilters")}
                    </Button>
                  }
                />
              ) : tab === "history" ? (
                <EmptyState size="sm" icon={<Inbox />} title={t("queue.empty.history")} description={t("queue.empty.historyHint")} />
              ) : (
                <ListEmptyHint />
              )
            ) : (
              <ActionList
                items={items}
                focusedId={effectiveId}
                checked={checked}
                onFocus={setFocusedId}
                onToggleCheck={toggleCheck}
                history={tab === "history"}
                selectable={tab === "pending"}
                loadMore={
                  tab === "history"
                    ? { hasMore: !!historyQuery.hasNextPage, loading: historyQuery.isFetchingNextPage, onLoad: () => void historyQuery.fetchNextPage() }
                    : undefined
                }
              />
            )}
          </div>
          {tab === "pending" && pendingItems.length > 0 ? <KeyboardHints /> : null}
        </aside>

        <section className="flex min-h-0 min-w-0 flex-col bg-bg" aria-label={t("queue.detail")}>
          {loading || (effectiveId && !focused && detailLoading) ? (
            <ActionDetailSkeleton />
          ) : focused ? (
            <ActionDetail
              key={focused.id}
              action={focused}
              tools={tools}
              guidelines={guidelines}
              tags={tags}
              onApprove={approveFocused}
              onReject={() => setRejectFor([focused.id])}
              onEdit={() => setEditOpen(true)}
              onRule={() => setRuleOpen(true)}
            />
          ) : tab === "pending" && !filtersActive ? (
            <QueueEmpty noClients={noClients} />
          ) : (
            <div className="flex flex-1 items-center justify-center">
              <EmptyState size="sm" icon={<Inbox />} title={t("queue.selectTitle")} description={t("queue.selectHint")} />
            </div>
          )}
        </section>
      </div>

      <RejectDialog
        open={rejectFor !== null}
        onOpenChange={(v) => !v && setRejectFor(null)}
        count={rejectFor?.length ?? 0}
        summary={rejectFor?.length === 1 ? items.find((a) => a.id === rejectFor[0])?.summary : undefined}
        onConfirm={async (note) => {
          const ids = rejectFor ?? [];
          if (ids.length === 1) {
            const action = items.find((a) => a.id === ids[0]);
            if (!action) return;
            const next = nextPendingAfter(action.id);
            await qa.reject(action, note);
            if (focused?.id === action.id && next) setFocusedId(next);
          } else {
            await qa.rejectMany(ids, note);
            setChecked(new Set());
          }
        }}
      />
      <EditApproveDialog
        open={editOpen}
        onOpenChange={setEditOpen}
        action={canAct(focused) ? focused : null}
        onConfirm={async (args, note) => {
          if (!canAct(focused)) return;
          const next = nextPendingAfter(focused.id);
          await qa.editAndApprove(focused, args, note);
          if (next) setFocusedId(next);
        }}
      />
      <ConfirmDialog
        open={!!permanentAsk?.open}
        onOpenChange={(v) => !v && setPermanentAsk((p) => p && { ...p, open: false })}
        title={t("operation.permanentConfirmTitle")}
        description={
          permanentAsk?.summary
            ? t("operation.permanentConfirmBody", { summary: permanentAsk.summary })
            : t("operation.permanentConfirmMany", { count: permanentAsk?.count ?? 0 })
        }
        confirmLabel={permanentAsk?.summary ? t("operation.permanentApprove") : t("operation.permanentApproveMany")}
        onConfirm={() => {
          const pick = permanentAsk;
          setPermanentAsk((p) => p && { ...p, open: false });
          if (!pick?.open) return;
          if (pick.summary !== null && pick.ids.length === 1) {
            const action = items.find((a) => a.id === pick.ids[0]) ?? (focused?.id === pick.ids[0] ? focused : null);
            if (canAct(action)) approveNow(action);
          } else {
            approveIds(pick.ids);
          }
        }}
      />
      <RuleDialog
        open={ruleOpen}
        onOpenChange={setRuleOpen}
        action={canAct(focused) ? focused : null}
        onConfirm={async (how, description) => {
          if (!canAct(focused)) return;
          const next = nextPendingAfter(focused.id);
          await qa.createRule(focused, how, description);
          if (next) setFocusedId(next);
        }}
      />
    </div>
  );
}

function KeyboardHints() {
  const { t } = useT();
  return (
    <div className="flex shrink-0 flex-wrap items-center gap-x-3 gap-y-1 border-t border-border bg-bg px-4 py-2 text-xs text-fg-subtle">
      <span className="flex items-center gap-1">
        <KbdCombo combo="j" />
        <KbdCombo combo="k" /> {t("queue.hint.move")}
      </span>
      <span className="flex items-center gap-1">
        <KbdCombo combo="x" /> {t("queue.hint.select")}
      </span>
      <span className="flex items-center gap-1">
        <KbdCombo combo="?" /> {t("queue.hint.more")}
      </span>
    </div>
  );
}

/** List column when the queue is empty: short and calm. */
function ListEmptyHint() {
  const { t } = useT();
  return (
    <div className="flex flex-col items-center px-6 py-12 text-center">
      <CheckCheck className="size-6 text-success" />
      <p className="mt-2 text-base font-medium text-fg">{t("queue.empty.listTitle")}</p>
      <p className="mt-1 text-sm text-fg-subtle">{t("queue.empty.listHint")}</p>
    </div>
  );
}

/** Detail column when nothing is waiting: the main empty state. */
function QueueEmpty({ noClients }: { noClients: boolean }) {
  const { t } = useT();
  return (
    <div className="flex flex-1 items-center justify-center overflow-y-auto">
      <EmptyState
        icon={<BrandMark simple className="size-8" />}
        title={t("queue.empty.title")}
        description={noClients ? t("queue.empty.noClients") : t("queue.empty.hint")}
        actions={
          noClients ? (
            <Button variant="primary" icon={<Plug />} onClick={() => navigate("keys", { new: "1" })}>
              {t("queue.empty.connect")}
            </Button>
          ) : (
            <>
              <Button icon={<KeyRound />} onClick={() => navigate("keys")}>
                {t("queue.empty.keys")}
              </Button>
              <Button variant="ghost" onClick={() => navigate("activity")}>
                {t("queue.empty.activity")}
              </Button>
            </>
          )
        }
      >
        <ul className={cn("grid max-w-md grid-cols-1 gap-2 text-left text-sm text-fg-subtle")}>
          <li className="flex gap-2">
            <span className="mt-1.5 size-1.5 shrink-0 rounded-full bg-primary" />
            {t("queue.empty.point1")}
          </li>
          <li className="flex gap-2">
            <span className="mt-1.5 size-1.5 shrink-0 rounded-full bg-primary" />
            {t("queue.empty.point2")}
          </li>
          <li className="flex gap-2">
            <span className="mt-1.5 size-1.5 shrink-0 rounded-full bg-pending" />
            {t("queue.empty.point3")}
          </li>
        </ul>
      </EmptyState>
    </div>
  );
}
