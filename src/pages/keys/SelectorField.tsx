import { useMemo, useRef, useState, type ReactNode } from "react";
import { cn } from "@/lib/cn";
import { useLocalT } from "@/i18n";
import type { Selector } from "@/lib/api/types";
import { Checkbox, FormField, SearchInput, SegmentedControl, TagPicker } from "@/components/ui";
import { messages } from "./messages";

export interface SelectorItem {
  id: string;
  label: string;
  hint?: string;
  icon?: ReactNode;
}

type Mode = Selector["mode"];

export interface SelectorFieldProps {
  label: string;
  hint: string;
  value: Selector;
  onChange: (value: Selector) => void;
  items: SelectorItem[];
  /** Offer "Nessuno" (not meaningful for tools). */
  allowNone: boolean;
  /** Inline validation message (shown after a step attempt). */
  error?: string | null;
}

/** The Selector model of API keys: all / by tag / specific / none. */
export function SelectorField({ label, hint, value, onChange, items, allowNone, error }: SelectorFieldProps) {
  const lt = useLocalT(messages);
  const [search, setSearch] = useState("");
  // Remember the picks of each mode while the user flips between modes.
  const memory = useRef<{ tags: string[]; only: string[] }>({
    tags: value.mode === "tags" ? value.ids : [],
    only: value.mode === "only" ? value.ids : [],
  });
  if (value.mode === "tags") memory.current.tags = value.ids;
  if (value.mode === "only") memory.current.only = value.ids;

  const setMode = (mode: Mode) => {
    if (mode === "all") onChange({ mode: "all" });
    else if (mode === "none") onChange({ mode: "none" });
    else if (mode === "tags") onChange({ mode: "tags", ids: memory.current.tags });
    else onChange({ mode: "only", ids: memory.current.only });
  };

  const options: { value: Mode; label: string }[] = [
    { value: "all", label: lt("wiz.mode.all") },
    { value: "tags", label: lt("wiz.mode.tags") },
    { value: "only", label: lt("wiz.mode.only") },
    ...(allowNone ? [{ value: "none" as const, label: lt("wiz.mode.none") }] : []),
  ];

  const visible = useMemo(() => {
    const q = search.trim().toLowerCase();
    return q ? items.filter((i) => `${i.label} ${i.hint ?? ""}`.toLowerCase().includes(q)) : items;
  }, [items, search]);

  const toggle = (itemId: string, on: boolean) => {
    if (value.mode !== "only") return;
    onChange({ mode: "only", ids: on ? [...value.ids, itemId] : value.ids.filter((x) => x !== itemId) });
  };

  return (
    <FormField label={label} hint={hint} error={error}>
      <div className="flex flex-col gap-2.5 rounded-lg border border-border bg-surface-2/50 p-3">
        <SegmentedControl<Mode>
          aria-label={lt("wiz.mode.label", { what: label })}
          value={value.mode}
          onValueChange={setMode}
          options={options}
          size="sm"
          className="self-start"
        />
        {value.mode === "tags" ? (
          <div className="flex flex-col gap-1.5">
            <TagPicker value={value.ids} onChange={(ids) => onChange({ mode: "tags", ids })} allowCreate={false} />
            <p className="text-sm text-fg-subtle">{lt("wiz.tagsHint")}</p>
          </div>
        ) : null}
        {value.mode === "only" ? (
          items.length === 0 ? (
            <p className="py-1 text-sm text-fg-subtle">{lt("wiz.noItems")}</p>
          ) : (
            <div className="flex flex-col gap-2">
              {items.length > 8 ? <SearchInput size="sm" value={search} onValueChange={setSearch} placeholder={lt("wiz.search")} aria-label={lt("wiz.search")} /> : null}
              <ul role="group" aria-label={label} className={cn("max-h-44 overflow-y-auto rounded-md border border-border bg-surface p-1")}>
                {visible.length === 0 ? <li className="px-2 py-2 text-sm text-fg-subtle">{lt("wiz.noMatches")}</li> : null}
                {visible.map((item) => (
                  <li key={item.id} className="rounded px-2 py-1.5 hover:bg-surface-hover">
                    <Checkbox
                      checked={value.ids.includes(item.id)}
                      onCheckedChange={(on) => toggle(item.id, on)}
                      label={
                        <span className="flex items-center gap-2">
                          {item.icon}
                          {item.label}
                          {item.hint ? <span className="truncate text-sm text-fg-subtle">{item.hint}</span> : null}
                        </span>
                      }
                    />
                  </li>
                ))}
              </ul>
              <p className="text-sm text-fg-subtle" aria-live="polite">
                {lt("wiz.onlyHint")} {lt("wiz.selectedCount", { count: value.ids.length })}
              </p>
            </div>
          )
        ) : null}
      </div>
    </FormField>
  );
}
