import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { CircleAlert, CircleCheck, Download, FilterX, Plug, SearchX, X } from "lucide-react";
import { useQuery } from "@tanstack/react-query";
import { cn } from "@/lib/cn";
import { useLocalT, useT } from "@/i18n";
import { useDebounced, useHotkey } from "@/lib/hooks";
import { navigate, useRoute } from "@/lib/router";
import { formatDuration, formatTime, parseTs } from "@/lib/format";
import { toolMeta, familyTileClass } from "@/lib/tools";
import { invoke, errorMessage } from "@/lib/api";
import { qk, useApiKeys, useApiMutation, useInfiniteActivity, useTools } from "@/lib/api/hooks";
import type { ActivityEntry, ActivityFilter, ActivityKind } from "@/lib/api/types";
import {
  Badge,
  Button,
  EmptyState,
  ErrorState,
  Input,
  PageHeader,
  SearchInput,
  SegmentedControl,
  Select,
  Skeleton,
  Spinner,
  StatusDot,
  toast,
} from "@/components/ui";
import { ActivityDetail } from "./ActivityDetail";
import { KindBadge, OriginBadge, kindIcon } from "./parts";
import { activityMessages } from "./messages";

const ALL = "__all";
type KindFilter = "all" | ActivityKind;
type Outcome = typeof ALL | "ok" | "error";
type Origin = typeof ALL | "telegram";
type Period = typeof ALL | "today" | "24h" | "7d" | "30d" | "custom";

const PAGE_SIZE = 100;
const DAY_MS = 86_400_000;

type Row = { type: "day"; key: string; label: string } | { type: "entry"; key: string; entry: ActivityEntry };

function startOfDay(ms: number): number {
  const d = new Date(ms);
  d.setHours(0, 0, 0, 0);
  return d.getTime();
}

/** Parses a `yyyy-mm-dd` value of a date input as a local day boundary. */
function dayBoundary(value: string, end: boolean): string | null {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return null;
  const [y, m, d] = value.split("-").map(Number);
  const date = end ? new Date(y, m - 1, d, 23, 59, 59, 999) : new Date(y, m - 1, d, 0, 0, 0, 0);
  return Number.isNaN(date.getTime()) ? null : date.toISOString();
}

export default function ActivityPage() {
  const { t, language } = useT();
  const lt = useLocalT(activityMessages);
  const route = useRoute();
  const actionParam = route.params.get("action");

  const [search, setSearch] = useState("");
  const [kind, setKind] = useState<KindFilter>("all");
  const [tool, setTool] = useState<string>(ALL);
  const [keyId, setKeyId] = useState<string>(ALL);
  const [outcome, setOutcome] = useState<Outcome>(ALL);
  const [origin, setOrigin] = useState<Origin>(ALL);
  const [period, setPeriod] = useState<Period>(ALL);
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [focusedId, setFocusedId] = useState<string | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  const debouncedSearch = useDebounced(search, 250);
  const rangeInvalid = period === "custom" && !!from && !!to && from > to;

  const since = useMemo(() => {
    // Anchored to the minute so the query key stays stable between renders.
    const now = Math.floor(Date.now() / 60_000) * 60_000;
    switch (period) {
      case "today":
        return new Date(startOfDay(now)).toISOString();
      case "24h":
        return new Date(now - DAY_MS).toISOString();
      case "7d":
        return new Date(now - 7 * DAY_MS).toISOString();
      case "30d":
        return new Date(now - 30 * DAY_MS).toISOString();
      case "custom":
        return dayBoundary(from, false);
      default:
        return null;
    }
  }, [period, from]);
  const until = period === "custom" && !rangeInvalid ? dayBoundary(to, true) : null;

  const filter: ActivityFilter = useMemo(
    () => ({
      kinds: kind === "all" ? undefined : [kind],
      tool: tool === ALL ? null : tool,
      api_key_id: keyId === ALL ? null : keyId,
      ok: outcome === ALL ? null : outcome === "ok",
      origin: origin === ALL ? null : origin,
      search: debouncedSearch.trim() || null,
      since: rangeInvalid ? null : since,
      until,
    }),
    [kind, tool, keyId, outcome, origin, debouncedSearch, since, until, rangeInvalid],
  );

  const filtersActive = kind !== "all" || tool !== ALL || keyId !== ALL || outcome !== ALL || origin !== ALL || period !== ALL || search.trim() !== "";
  const resetFilters = () => {
    setSearch("");
    setKind("all");
    setTool(ALL);
    setKeyId(ALL);
    setOutcome(ALL);
    setOrigin(ALL);
    setPeriod(ALL);
    setFrom("");
    setTo("");
  };

  const infinite = useInfiniteActivity(filter, PAGE_SIZE);
  // Entries linked to one action (#/activity?action=<id>).
  const linked = useQuery({
    queryKey: [...qk.activity, "linked", actionParam],
    queryFn: () => invoke("activity_list", { filter: { action_id: actionParam, limit: 500 } }),
    enabled: !!actionParam,
  });
  const { data: tools } = useTools();
  const { data: keys } = useApiKeys();

  const entries: ActivityEntry[] = useMemo(() => {
    if (actionParam) return linked.data?.items ?? [];
    return infinite.data?.pages.flatMap((p) => p.items) ?? [];
  }, [actionParam, linked.data, infinite.data]);
  const total = actionParam ? entries.length : (infinite.data?.pages[0]?.total ?? 0);
  const active = actionParam ? linked : infinite;

  // Day separators are rows of the virtual list too.
  const rows: Row[] = useMemo(() => {
    const out: Row[] = [];
    let lastDay = "";
    const todayStart = startOfDay(Date.now());
    const fmt = new Intl.DateTimeFormat(language === "it" ? "it-IT" : "en-GB", { weekday: "long", day: "numeric", month: "long" });
    for (const entry of entries) {
      const ms = parseTs(entry.ts) ?? 0;
      const day = startOfDay(ms);
      const dayKey = String(day);
      if (dayKey !== lastDay) {
        lastDay = dayKey;
        const label = day === todayStart ? lt("today") : day === todayStart - DAY_MS ? lt("yesterday") : fmt.format(ms);
        out.push({ type: "day", key: `d${dayKey}`, label });
      }
      out.push({ type: "entry", key: entry.id, entry });
    }
    return out;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [entries, language]);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => (rows[i]?.type === "day" ? 36 : 52),
    getItemKey: (i) => rows[i]?.key ?? i,
    overscan: 14,
  });
  const items = virtualizer.getVirtualItems();

  // Fetch the next page when the end of the list is close.
  const lastVisible = items.length ? items[items.length - 1].index : -1;
  useEffect(() => {
    if (actionParam) return;
    if (lastVisible >= rows.length - 20 && infinite.hasNextPage && !infinite.isFetchingNextPage) {
      void infinite.fetchNextPage();
    }
  }, [actionParam, lastVisible, rows.length, infinite]);

  const entryRows = useMemo(() => rows.flatMap((r, index) => (r.type === "entry" ? [{ id: r.entry.id, index }] : [])), [rows]);
  const openEntry = entries.find((e) => e.id === openId) ?? null;

  const move = useCallback(
    (delta: number) => {
      if (!entryRows.length) return;
      const base = openId ?? focusedId;
      const at = entryRows.findIndex((r) => r.id === base);
      const next = entryRows[Math.min(entryRows.length - 1, Math.max(0, at < 0 ? (delta > 0 ? 0 : entryRows.length - 1) : at + delta))];
      setFocusedId(next.id);
      if (openId) setOpenId(next.id);
      virtualizer.scrollToIndex(next.index, { align: "auto" });
    },
    [entryRows, openId, focusedId, virtualizer],
  );

  useHotkey(["j", "arrowdown"], () => move(1), { allowInModals: true });
  useHotkey(["k", "arrowup"], () => move(-1), { allowInModals: true });
  useHotkey("enter", () => focusedId && setOpenId(focusedId), { enabled: !!focusedId && !openId });
  useHotkey("/", () => searchRef.current?.focus());

  const exportCsv = useApiMutation("activity_export_csv", {
    onSuccess: (saved) => {
      if (!saved) return;
      toast.success(lt("exported"), {
        description: saved.count !== null ? lt("exportedBody", { count: saved.count, path: saved.path }) : lt("exportedNoCount", { path: saved.path }),
      });
    },
    onError: (e) => toast.error(lt("exportFailed"), { description: errorMessage(e) }),
  });

  const toolOptions = useMemo(
    () => [
      { value: ALL, label: lt("toolAll") },
      ...(tools ?? []).map((tool) => {
        const meta = toolMeta(tool.name);
        const Icon = meta.icon;
        return { value: tool.name, label: meta.label ? t(meta.label) : tool.name, description: tool.name, icon: <Icon className="size-3.5" /> };
      }),
    ],
    [tools, t, lt],
  );
  const keyOptions = [{ value: ALL, label: lt("keyAll") }, ...(keys ?? []).map((k) => ({ value: k.id, label: k.name }))];

  // The unfiltered total is only needed to word the description while filters are on.
  const unfiltered = useQuery({
    queryKey: [...qk.activity, "total"],
    queryFn: () => invoke("activity_list", { filter: { limit: 1 } }),
    enabled: filtersActive,
  });
  const hasAnyActivity = filtersActive ? (unfiltered.data?.total ?? 1) > 0 : total > 0;
  const descriptionText = actionParam
    ? undefined
    : filtersActive && unfiltered.data
      ? lt("descriptionFiltered", { count: total, total: unfiltered.data.total })
      : lt("descriptionTotal", { count: total });

  const initialLoading = active.isLoading;
  const isEmpty = !initialLoading && !active.isError && entries.length === 0;

  return (
    <div className="flex h-full flex-col">
      <PageHeader
        title={lt("title")}
        description={descriptionText}
        actions={
          <>
            <span className="mr-1 hidden items-center gap-1.5 text-sm text-fg-subtle min-[900px]:flex">
              <StatusDot tone="success" pulse />
              {lt("live")}
            </span>
            <Button
              variant="secondary"
              icon={<Download />}
              loading={exportCsv.isPending}
              disabled={entries.length === 0}
              onClick={() => exportCsv.mutate({ filter: { ...filter, limit: null, offset: null } })}
            >
              {exportCsv.isPending ? lt("exporting") : lt("exportCsv")}
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-2 pb-3">
          <div className="flex flex-wrap items-center gap-2">
            <SearchInput
              ref={searchRef}
              value={search}
              onValueChange={setSearch}
              placeholder={lt("search")}
              aria-label={lt("searchLabel")}
              clearLabel={t("common.clear")}
              className="min-w-[200px] flex-1 basis-[240px]"
            />
            <SegmentedControl<KindFilter>
              aria-label={lt("kindFilterLabel")}
              value={kind}
              onValueChange={setKind}
              options={[
                { value: "all", label: lt("kindAll") },
                { value: "read", label: lt("kindRead") },
                { value: "execute", label: lt("kindExecute") },
                { value: "auth", label: lt("kindAuth") },
                { value: "system", label: lt("kindSystem") },
              ]}
            />
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <Select value={tool} onValueChange={setTool} options={toolOptions} aria-label={lt("toolLabel")} size="sm" className="w-[190px]" />
            <Select value={keyId} onValueChange={setKeyId} options={keyOptions} aria-label={lt("keyLabel")} size="sm" className="w-[170px]" />
            <Select<Outcome>
              value={outcome}
              onValueChange={setOutcome}
              aria-label={lt("outcomeLabel")}
              size="sm"
              className="w-[150px]"
              options={[
                { value: ALL, label: lt("outcomeAll") },
                { value: "ok", label: lt("outcomeOk") },
                { value: "error", label: lt("outcomeError") },
              ]}
            />
            <Select<Origin>
              value={origin}
              onValueChange={setOrigin}
              aria-label={lt("originLabel")}
              size="sm"
              className="w-[160px]"
              options={[
                { value: ALL, label: lt("originAll") },
                { value: "telegram", label: lt("originTelegram") },
              ]}
            />
            <Select<Period>
              value={period}
              onValueChange={setPeriod}
              aria-label={lt("periodLabel")}
              size="sm"
              className="w-[170px]"
              options={[
                { value: ALL, label: lt("periodAny") },
                { value: "today", label: lt("periodToday") },
                { value: "24h", label: lt("period24h") },
                { value: "7d", label: lt("period7d") },
                { value: "30d", label: lt("period30d") },
                { value: "custom", label: lt("periodCustom") },
              ]}
            />
            {period === "custom" ? (
              <div className="flex items-center gap-1.5">
                <Input type="date" size="sm" value={from} max={to || undefined} onChange={(e) => setFrom(e.target.value)} aria-label={lt("dateFrom")} className="w-[140px]" invalid={rangeInvalid} />
                <span className="text-sm text-fg-subtle">–</span>
                <Input type="date" size="sm" value={to} min={from || undefined} onChange={(e) => setTo(e.target.value)} aria-label={lt("dateTo")} className="w-[140px]" invalid={rangeInvalid} />
              </div>
            ) : null}
            {filtersActive ? (
              <Button size="sm" variant="ghost" icon={<FilterX />} onClick={resetFilters}>
                {lt("resetFilters")}
              </Button>
            ) : null}
            {rangeInvalid ? <span className="text-sm text-danger-fg">{lt("dateRangeInvalid")}</span> : null}
          </div>
          {actionParam ? (
            <div className="flex items-center gap-2">
              <Badge tone="primary" size="md">
                <span className="max-w-[360px] truncate">{lt("actionFilter", { id: actionParam })}</span>
                <button type="button" aria-label={lt("actionFilterClear")} className="-mr-1 rounded-full p-0.5 hover:bg-primary/15" onClick={() => navigate("activity")}>
                  <X className="size-3" />
                </button>
              </Badge>
            </div>
          ) : null}
        </div>
      </PageHeader>

      <div className="relative min-h-0 flex-1">
        {initialLoading ? (
          <ListSkeleton />
        ) : active.isError ? (
          <ErrorState error={active.error} onRetry={() => void (actionParam ? linked.refetch() : infinite.refetch())} />
        ) : isEmpty ? (
          actionParam || (filtersActive && hasAnyActivity) ? (
            <EmptyState
              icon={<SearchX />}
              title={lt("emptyFilteredTitle")}
              description={lt("emptyFilteredBody")}
              actions={
                <Button variant="secondary" icon={<FilterX />} onClick={() => (actionParam ? navigate("activity") : resetFilters())}>
                  {actionParam ? lt("actionFilterClear") : lt("resetFilters")}
                </Button>
              }
            />
          ) : (
            <EmptyState
              icon={<Plug />}
              title={lt("emptyTitle")}
              description={lt("emptyBody")}
              actions={
                <Button variant="primary" icon={<Plug />} onClick={() => navigate("keys", { new: "1" })}>
                  {lt("emptyAction")}
                </Button>
              }
            />
          )
        ) : (
          <div ref={scrollRef} className="@container h-full overflow-y-auto" role="listbox" aria-label={lt("listLabel")} tabIndex={0}
            onFocus={(e) => {
              if (e.target === e.currentTarget && !focusedId && entryRows[0]) setFocusedId(entryRows[0].id);
            }}
          >
            <div style={{ height: virtualizer.getTotalSize() }} className="relative w-full">
              {items.map((v) => {
                const row = rows[v.index];
                if (!row) return null;
                return (
                  <div key={v.key} data-index={v.index} className="absolute top-0 left-0 w-full" style={{ height: v.size, transform: `translateY(${v.start}px)` }}>
                    {row.type === "day" ? (
                      <div className="flex h-full items-end px-6 pb-1.5 text-xs font-semibold tracking-wide text-fg-subtle uppercase">{row.label}</div>
                    ) : (
                      <EntryRow
                        entry={row.entry}
                        focused={focusedId === row.entry.id}
                        onSelect={() => {
                          setFocusedId(row.entry.id);
                          setOpenId(row.entry.id);
                        }}
                      />
                    )}
                  </div>
                );
              })}
            </div>
            {infinite.isFetchingNextPage ? (
              <div className="flex items-center justify-center gap-2 py-3 text-sm text-fg-subtle">
                <Spinner className="size-3.5" />
                {lt("loadingMore")}
              </div>
            ) : null}
          </div>
        )}
      </div>

      <ActivityDetail
        entry={openEntry}
        onClose={() => setOpenId(null)}
        onPrev={entryRows.findIndex((r) => r.id === openId) > 0 ? () => move(-1) : undefined}
        onNext={entryRows.findIndex((r) => r.id === openId) < entryRows.length - 1 ? () => move(1) : undefined}
      />
    </div>
  );
}

function EntryRow({ entry, focused, onSelect }: { entry: ActivityEntry; focused: boolean; onSelect: () => void }) {
  const { t, language } = useT();
  const lt = useLocalT(activityMessages);
  const meta = toolMeta(entry.tool);
  const Icon = entry.tool ? meta.icon : kindIcon(entry.kind);
  const toolLabel = entry.tool ? (meta.label ? t(meta.label) : entry.tool) : null;
  return (
    <div
      role="option"
      aria-selected={focused}
      data-id={entry.id}
      onClick={onSelect}
      className={cn(
        "group relative flex h-full cursor-default items-center gap-3 border-b border-border/60 px-6 transition-colors duration-(--duration-fast)",
        focused ? "bg-surface" : "hover:bg-surface/60",
      )}
    >
      {focused ? <span className="absolute inset-y-0 left-0 w-[3px] bg-primary" aria-hidden /> : null}
      <span className="w-11 shrink-0 text-sm text-fg-subtle tabular">{formatTime(entry.ts, language)}</span>
      <span className={cn("flex size-8 shrink-0 items-center justify-center rounded-lg [&_svg]:size-4", familyTileClass(entry.tool ? meta.family : "system", !entry.ok))}>
        <Icon />
      </span>
      <div className="min-w-0 flex-1">
        <p className="flex min-w-0 items-center gap-2 text-base text-fg">
          <span className="truncate">{entry.summary}</span>
          {entry.origin === "telegram" ? <OriginBadge actor={entry.actor} size="sm" /> : null}
        </p>
        <p className={cn("truncate text-sm", entry.ok ? "text-fg-subtle" : "text-danger-fg")}>
          {entry.ok ? (toolLabel ?? lt("noKey")) : (entry.error ?? toolLabel)}
          {entry.ok && entry.tool && toolLabel !== entry.tool ? <span className="ml-1.5 font-mono text-xs text-fg-faint">{entry.tool}</span> : null}
        </p>
      </div>
      <span className="hidden w-[150px] shrink-0 truncate text-sm text-fg-muted @2xl:block">{entry.api_key_name ?? <span className="text-fg-faint">—</span>}</span>
      <span className="hidden w-[84px] shrink-0 @xl:block">
        <KindBadge kind={entry.kind} size="sm" />
      </span>
      <span className="hidden w-[60px] shrink-0 text-right text-sm text-fg-subtle tabular @3xl:block">{entry.duration_ms !== null ? formatDuration(entry.duration_ms, language) : ""}</span>
      <span className="flex w-6 shrink-0 justify-end" title={entry.ok ? lt("outcomeBadgeOk") : lt("outcomeBadgeError")}>
        {entry.ok ? <CircleCheck className="size-4 text-success" aria-label={lt("outcomeBadgeOk")} /> : <CircleAlert className="size-4 text-danger" aria-label={lt("outcomeBadgeError")} />}
      </span>
    </div>
  );
}

function ListSkeleton() {
  return (
    <div className="flex flex-col" aria-hidden>
      {Array.from({ length: 9 }, (_, i) => (
        <div key={i} className="flex h-[52px] items-center gap-3 border-b border-border/60 px-6">
          <Skeleton className="h-3.5 w-11" />
          <Skeleton className="size-8 rounded-lg" />
          <div className="flex flex-1 flex-col gap-1.5">
            <Skeleton className="h-3.5 w-3/5" />
            <Skeleton className="h-3 w-1/4" />
          </div>
        </div>
      ))}
    </div>
  );
}
