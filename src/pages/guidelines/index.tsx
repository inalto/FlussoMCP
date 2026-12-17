import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Eye, Lightbulb, MousePointerClick, Pencil, Plus, ScrollText } from "lucide-react";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { qk, useApiMutation, useGuidelines, useTags } from "@/lib/api/hooks";
import type { Guideline } from "@/lib/api/types";
import { useHotkey } from "@/lib/hooks";
import { Button, ConfirmDialog, EmptyState, ErrorState, PageHeader, Skeleton, Tabs, toast } from "@/components/ui";
import { GuidelineEditor, type EditorDraft } from "./GuidelineEditor";
import { GuidelineList } from "./GuidelineList";
import { PreviewPanel } from "./PreviewPanel";
import { messages } from "./messages";

type Mode = "edit" | "preview";
/** Selection: an existing id, "new" (form for a new one) or null. */
type Selection = string | "new" | null;

const TAG_EMAIL = "00000000-0000-7000-8000-000000000001";
const TAG_FILE = "00000000-0000-7000-8000-000000000002";

export default function GuidelinesPage() {
  const { t } = useT();
  const lt = useLocalT(messages);
  const qc = useQueryClient();
  const listQ = useGuidelines();
  const { data: tags } = useTags();

  const [selection, setSelection] = useState<Selection>(null);
  const [seed, setSeed] = useState<Partial<EditorDraft> | undefined>(undefined);
  const [formKey, setFormKey] = useState(0);
  const [mode, setMode] = useState<Mode>("edit");
  const [dirty, setDirty] = useState(false);
  const [pending, setPending] = useState<{ selection: Selection; seed?: Partial<EditorDraft> } | null>(null);

  const items = useMemo(() => [...(listQ.data ?? [])].sort((a, b) => a.sort - b.sort), [listQ.data]);
  const selected: Guideline | null = selection && selection !== "new" ? (items.find((g) => g.id === selection) ?? null) : null;
  // A selected guideline that disappeared (deleted elsewhere) falls back to nothing.
  const effectiveSelection: Selection = selection === "new" ? "new" : selected ? selection : null;

  const reorder = useApiMutation("guidelines_reorder");
  const toggle = useApiMutation("guideline_set_enabled", {
    onError: (e) => toast.error(lt("editor.saveFailed"), { description: errorMessage(e) }),
  });

  const go = useCallback((next: Selection, nextSeed?: Partial<EditorDraft>) => {
    setSelection(next);
    setSeed(nextSeed);
    setFormKey((k) => k + 1);
    setMode("edit");
    setDirty(false);
  }, []);

  // Open the first guideline once, so the editor is never an empty box on arrival.
  const autoSelected = useRef(false);
  useEffect(() => {
    if (!autoSelected.current && items.length > 0) {
      autoSelected.current = true;
      if (selection === null) setSelection(items[0].id);
    }
  }, [items, selection]);

  /** Change the selection, asking before throwing away unsaved edits. */
  const request = (next: Selection, nextSeed?: Partial<EditorDraft>) => {
    if (next === effectiveSelection && next !== "new") {
      setMode("edit");
      return;
    }
    if (dirty) setPending({ selection: next, seed: nextSeed });
    else go(next, nextSeed);
  };

  useHotkey("n", () => request("new"));

  const onReorder = (ids: string[], movedId: string) => {
    const prev = qc.getQueryData<Guideline[]>(qk.guidelines);
    qc.setQueryData<Guideline[]>(qk.guidelines, (old) =>
      old?.map((g) => ({ ...g, sort: ids.indexOf(g.id) })).sort((a, b) => a.sort - b.sort),
    );
    reorder.mutate(
      { ids },
      {
        onSuccess: () => {
          const title = items.find((g) => g.id === movedId)?.title ?? "";
          const live = document.getElementById("gl-live");
          if (live) live.textContent = lt("row.moved", { title, pos: ids.indexOf(movedId) + 1, total: ids.length });
        },
        onError: (e) => {
          if (prev) qc.setQueryData(qk.guidelines, prev);
          toast.error(lt("row.reorderFailed"), { description: errorMessage(e) });
        },
      },
    );
  };

  const emailTag = tags?.some((x) => x.id === TAG_EMAIL) ? [TAG_EMAIL] : [];
  const fileTag = tags?.some((x) => x.id === TAG_FILE) ? [TAG_FILE] : [];
  const templates: (EditorDraft & { key: string })[] = [
    { key: "tone", title: lt("tpl.tone.title"), body: lt("tpl.tone.body"), scope: emailTag.length ? "tags" : "global", tag_ids: emailTag, enabled: true },
    { key: "files", title: lt("tpl.files.title"), body: lt("tpl.files.body"), scope: fileTag.length ? "tags" : "global", tag_ids: fileTag, enabled: true },
    { key: "ask", title: lt("tpl.ask.title"), body: lt("tpl.ask.body"), scope: "global", tag_ids: [], enabled: true },
  ];

  const activeCount = items.filter((g) => g.enabled).length;
  const header = (
    <PageHeader
      title={t("nav.guidelines")}
      description={items.length > 0 ? lt("subtitle.count", { count: items.length, active: activeCount }) : lt("subtitle.empty")}
      actions={
        <Button variant="primary" icon={<Plus />} shortcut="N" onClick={() => request("new")}>
          {lt("new")}
        </Button>
      }
    />
  );

  if (listQ.isPending) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        {header}
        <div className="flex min-h-0 flex-1 gap-0">
          <div className="w-[340px] shrink-0 space-y-2 border-r border-border p-4">
            {[0, 1, 2, 3].map((i) => (
              <Skeleton key={i} className="h-[74px] w-full" />
            ))}
          </div>
          <div className="flex-1 space-y-4 p-6">
            <Skeleton className="h-8 w-64" />
            <Skeleton className="h-48 w-full" />
          </div>
        </div>
      </div>
    );
  }
  if (listQ.error) {
    return (
      <div className="flex h-full min-h-0 flex-col">
        {header}
        <ErrorState error={listQ.error} onRetry={() => void listQ.refetch()} />
      </div>
    );
  }

  if (items.length === 0 && effectiveSelection !== "new") {
    return (
      <div className="flex h-full min-h-0 flex-col">
        {header}
        <div className="min-h-0 flex-1 overflow-y-auto">
          <EmptyState
            icon={<ScrollText />}
            title={lt("empty.title")}
            description={lt("empty.body")}
            actions={
              <Button variant="primary" icon={<Plus />} onClick={() => go("new")}>
                {lt("empty.create")}
              </Button>
            }
          >
            <div className="flex flex-col items-center gap-2.5">
              <p className="flex items-center gap-1.5 text-sm font-medium text-fg-muted">
                <Lightbulb className="size-3.5" />
                {lt("empty.ideas")}
              </p>
              <div className="flex max-w-3xl flex-wrap justify-center gap-3">
                {templates.map((tpl) => (
                  <button
                    key={tpl.key}
                    type="button"
                    onClick={() => go("new", tpl)}
                    className="w-60 rounded-xl border border-border bg-surface p-3.5 text-left shadow-xs transition-colors hover:border-primary/50 hover:bg-primary-soft/30"
                  >
                    <span className="block font-display text-base font-bold text-fg">{tpl.title}</span>
                    <span className="mt-1 line-clamp-3 block text-sm text-fg-subtle">{tpl.body}</span>
                    <span className="mt-2 block text-sm font-medium text-primary">{lt("tpl.use")}</span>
                  </button>
                ))}
              </div>
            </div>
          </EmptyState>
        </div>
      </div>
    );
  }

  return (
    <div className="flex h-full min-h-0 flex-col">
      {header}
      <div className="flex min-h-0 flex-1">
        <aside className="flex w-[340px] shrink-0 flex-col border-r border-border bg-surface-2/40 max-[1100px]:w-[300px]">
          <div className="min-h-0 flex-1 overflow-y-auto p-3">
            <GuidelineList
              items={items}
              tags={tags}
              selectedId={effectiveSelection === "new" ? null : effectiveSelection}
              onSelect={(id) => request(id)}
              onReorder={onReorder}
              onToggle={(id, enabled) => toggle.mutate({ id, enabled })}
            />
          </div>
          <p className="border-t border-border px-4 py-2.5 text-xs text-fg-subtle">{lt("list.hint")}</p>
          <div id="gl-live" className="sr-only" role="status" aria-live="polite" />
        </aside>

        <section className="flex min-w-0 flex-1 flex-col">
          <Tabs<Mode>
            aria-label={t("nav.guidelines")}
            value={mode}
            onValueChange={setMode}
            className="px-6"
            items={[
              { value: "edit", label: lt("tab.edit"), icon: <Pencil /> },
              { value: "preview", label: lt("tab.preview"), icon: <Eye /> },
            ]}
          />
          <div className="min-h-0 flex-1 overflow-y-auto">
            <div className="mx-auto max-w-[720px] px-6 py-5">
              {mode === "preview" ? <PreviewPanel dirty={dirty} highlightId={selected?.id ?? null} /> : null}
              <div hidden={mode === "preview"}>
                {effectiveSelection === null ? (
                  <EmptyState icon={<MousePointerClick />} title={lt("select.title")} description={lt("select.body")} />
                ) : (
                  <>
                    {effectiveSelection === "new" ? <h2 className="mb-4 font-display text-lg font-bold text-fg">{lt("editor.titleNew")}</h2> : null}
                    <GuidelineEditor
                      key={`${formKey}:${effectiveSelection}`}
                      guideline={selected}
                      seed={seed}
                      onDirtyChange={setDirty}
                      onSaved={(g, created) => {
                        if (created) go(g.id);
                      }}
                      onDeleted={() => go(null)}
                      onCancelNew={() => go(null)}
                    />
                  </>
                )}
              </div>
            </div>
          </div>
        </section>
      </div>

      <ConfirmDialog
        open={!!pending}
        onOpenChange={(open) => !open && setPending(null)}
        title={lt("discard.title")}
        description={lt("discard.body", { title: selected?.title ?? lt("editor.titleNew") })}
        confirmLabel={lt("discard.confirm")}
        onConfirm={() => {
          if (pending) go(pending.selection, pending.seed);
          setPending(null);
        }}
      />
    </div>
  );
}
