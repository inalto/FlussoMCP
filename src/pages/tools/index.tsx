import { useMemo, useRef, useState } from "react";
import { Layers, SearchX, Tag as TagIcon, TriangleAlert } from "lucide-react";
import { useT, useLocalT } from "@/i18n";
import { cn } from "@/lib/cn";
import { useHotkey, useLocalPref } from "@/lib/hooks";
import { useAutoRules, useTags, useTools } from "@/lib/api/hooks";
import type { Tag, ToolInfo } from "@/lib/api/types";
import { toolMeta, type ToolFamily } from "@/lib/tools";
import { Button, Card, EmptyState, ErrorState, PageHeader, SearchInput, SegmentedControl, Skeleton, TagChip } from "@/components/ui";
import { ToolRow } from "./ToolRow";
import { RulesSection } from "./RulesSection";
import { messages, toolHelp } from "./messages";

type ViewMode = "tag" | "area";

interface Group {
  key: string;
  title: React.ReactNode;
  tools: ToolInfo[];
}

const AREAS: ToolFamily[] = ["email", "file", "telegram", "system", "other"];

export default function ToolsPage() {
  const { t, language } = useT();
  const lt = useLocalT(messages);
  const toolsQ = useTools();
  const tagsQ = useTags();
  const rulesQ = useAutoRules();
  const [view, setView] = useLocalPref<ViewMode>("tools.view", "tag");
  const [search, setSearch] = useState("");
  const searchRef = useRef<HTMLInputElement>(null);

  useHotkey("/", () => searchRef.current?.focus());

  const tools = toolsQ.data;
  const tags = tagsQ.data;

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!tools) return [];
    if (!q) return tools;
    const tagName = (id: string) => tags?.find((x) => x.id === id)?.name.toLowerCase() ?? "";
    return tools.filter((tool) => {
      const meta = toolMeta(tool.name);
      const haystack = [tool.name, tool.title, meta.label ? t(meta.label) : "", toolHelp(language, tool.name) ?? "", ...tool.tag_ids.map(tagName)]
        .join(" ")
        .toLowerCase();
      return haystack.includes(q);
    });
  }, [tools, tags, search, t, language]);

  const groups = useMemo<Group[]>(() => {
    if (view === "area") {
      const label: Record<ToolFamily, string> = {
        email: lt("area.email"),
        file: lt("area.file"),
        telegram: lt("area.telegram"),
        system: lt("area.system"),
        other: lt("area.other"),
      };
      return AREAS.map((fam) => ({
        key: fam,
        title: <span className="font-display text-md font-bold text-fg">{label[fam]}</span>,
        tools: filtered.filter((x) => toolMeta(x.name).family === fam),
      })).filter((g) => g.tools.length > 0);
    }
    // By tag: a tool sits under its first tag (in the order of the Tags page).
    const order = (tags ?? []).map((x) => x.id);
    const byTag = new Map<string, ToolInfo[]>();
    const noTag: ToolInfo[] = [];
    for (const tool of filtered) {
      const first = [...tool.tag_ids].sort((a, b) => order.indexOf(a) - order.indexOf(b))[0];
      if (!first) noTag.push(tool);
      else byTag.set(first, [...(byTag.get(first) ?? []), tool]);
    }
    const result: Group[] = [];
    for (const tag of tags ?? []) {
      const list = byTag.get(tag.id);
      if (list) result.push({ key: tag.id, title: <TagTitle tag={tag} />, tools: list });
    }
    if (noTag.length > 0) {
      result.push({ key: "__none", title: <span className="font-display text-md font-bold text-fg-muted">{lt("group.noTag")}</span>, tools: noTag });
    }
    return result;
  }, [view, filtered, tags, lt]);

  const autoTools = (tools ?? []).filter((x) => x.kind === "execute" && x.enabled && x.approval === "auto");
  const execCount = (tools ?? []).filter((x) => x.kind === "execute").length;
  const rules = rulesQ.data ?? [];

  const header = (
    <PageHeader
      title={t("nav.tools")}
      description={tools ? lt("title.subtitle", { tools: tools.length, exec: execCount, rules: rules.length }) : undefined}
    >
      <div className="flex flex-wrap items-center gap-3 pb-3">
        <SearchInput
          ref={searchRef}
          value={search}
          onValueChange={setSearch}
          placeholder={lt("search.placeholder")}
          aria-label={lt("search.label")}
          clearLabel={t("common.clear")}
          className="w-72"
        />
        <SegmentedControl<ViewMode>
          aria-label={lt("view.label")}
          value={view}
          onValueChange={setView}
          options={[
            { value: "tag", label: lt("view.tag"), icon: <TagIcon /> },
            { value: "area", label: lt("view.area"), icon: <Layers /> },
          ]}
        />
      </div>
    </PageHeader>
  );

  if (toolsQ.isPending) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        {header}
        <div className="mx-auto w-full max-w-[920px] flex-1 space-y-3 overflow-y-auto px-6 py-5">
          {[0, 1, 2].map((i) => (
            <Skeleton key={i} className="h-28 w-full" />
          ))}
        </div>
      </div>
    );
  }
  if (toolsQ.error) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        {header}
        <ErrorState error={toolsQ.error} onRetry={() => void toolsQ.refetch()} />
      </div>
    );
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      {header}
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-[920px] flex-col gap-7 px-6 py-5">
          {autoTools.length > 0 ? (
            <div role="status" className="flex items-start gap-3 rounded-lg border border-pending-border bg-pending-soft px-4 py-3 text-pending-fg">
              <TriangleAlert className="mt-0.5 size-4 shrink-0" />
              <div className="text-base">
                <p className="font-medium">
                  {autoTools.length === 1 ? lt("autoBanner.one") : lt("autoBanner.other", { count: autoTools.length })}
                </p>
                <p className="mt-0.5 text-sm opacity-90">
                  {lt("autoBanner.body", { names: autoTools.map((x) => { const m = toolMeta(x.name); return m.label ? t(m.label) : x.title; }).join(", ") })}
                </p>
              </div>
            </div>
          ) : null}

          {groups.length === 0 ? (
            <Card>
              <EmptyState
                icon={<SearchX />}
                title={lt("empty.title")}
                description={lt("empty.body")}
                actions={
                  <Button variant="secondary" onClick={() => setSearch("")}>
                    {lt("empty.clear")}
                  </Button>
                }
              />
            </Card>
          ) : (
            groups.map((g) => (
              <section key={g.key} aria-label={g.key} className="flex flex-col gap-2.5">
                <div className="flex items-center gap-2.5">
                  {g.title}
                  <span className={cn("text-sm text-fg-subtle tabular")}>
                    {g.tools.length} · {lt("group.active", { count: g.tools.filter((x) => x.enabled).length })}
                  </span>
                </div>
                <Card>
                  <ul className="divide-y divide-border">
                    {g.tools.map((tool) => (
                      <ToolRow key={tool.name} tool={tool} />
                    ))}
                  </ul>
                </Card>
              </section>
            ))
          )}

          {rulesQ.error ? <ErrorState error={rulesQ.error} onRetry={() => void rulesQ.refetch()} /> : <RulesSection rules={rules} />}
        </div>
      </div>
    </div>
  );
}

function TagTitle({ tag }: { tag: Tag }) {
  return (
    <span className="flex items-center gap-2">
      <TagChip name={tag.name} color={tag.color} size="md" />
      {tag.description ? <span className="hidden text-sm text-fg-subtle sm:inline">{tag.description}</span> : null}
    </span>
  );
}
