import { useMemo, useState } from "react";
import { Command } from "cmdk";
import { Check, Plus, Tag as TagIcon } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { useApiMutation, useTags } from "@/lib/api/hooks";
import { errorMessage } from "@/lib/api";
import { TagChip } from "./badge";
import { Popover, PopoverContent, PopoverTrigger } from "./menu";
import { toast } from "./toast";

/** Palette proposed for new tags (readable in both themes). */
export const TAG_COLORS = ["#0B6E79", "#4F7CAC", "#7C5CC4", "#C2255C", "#D9480F", "#B08800", "#2F9E44", "#6B7280"];

export interface TagPickerProps {
  /** Selected tag ids. */
  value: string[];
  onChange: (ids: string[]) => void;
  /** Allow creating a tag from the search text. Default true. */
  allowCreate?: boolean;
  disabled?: boolean;
  /** Label of the add button. */
  placeholder?: string;
  className?: string;
  /** Show chips of the selection next to the button. Default true. */
  showSelection?: boolean;
}

/** Multi-select of tags with search and inline creation. Reads tags with `useTags()`. */
export function TagPicker({ value, onChange, allowCreate = true, disabled, placeholder, className, showSelection = true }: TagPickerProps) {
  const { t } = useT();
  const { data: tags = [] } = useTags();
  const create = useApiMutation("tag_create");
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");

  const selected = useMemo(() => value.map((id) => tags.find((x) => x.id === id)).filter((x) => !!x), [value, tags]);
  const trimmed = search.trim().replace(/[\s,]+/g, "-");
  const exists = tags.some((x) => x.name.toLowerCase() === trimmed.toLowerCase());

  const toggle = (id: string) => onChange(value.includes(id) ? value.filter((v) => v !== id) : [...value, id]);

  const createTag = () => {
    if (!trimmed || exists) return;
    const color = TAG_COLORS[tags.length % TAG_COLORS.length];
    create.mutate(
      { input: { name: trimmed, color } },
      {
        onSuccess: (tag) => {
          onChange([...value, tag.id]);
          setSearch("");
        },
        onError: (e) => toast.error(t("tags.createFailed"), { description: errorMessage(e) }),
      },
    );
  };

  return (
    <div className={cn("flex flex-wrap items-center gap-1.5", className)}>
      {showSelection
        ? selected.map((tag) => (
            <TagChip
              key={tag.id}
              name={tag.name}
              color={tag.color}
              onRemove={disabled ? undefined : () => toggle(tag.id)}
              removeLabel={t("tags.remove", { name: tag.name })}
            />
          ))
        : null}
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild disabled={disabled}>
          <button
            type="button"
            className="inline-flex h-[22px] items-center gap-1 rounded-full border border-dashed border-border-strong px-2 text-xs font-medium text-fg-subtle hover:border-fg-faint hover:text-fg disabled:opacity-50"
          >
            <Plus className="size-3" />
            {placeholder ?? t("tags.add")}
          </button>
        </PopoverTrigger>
        <PopoverContent className="w-64 p-0">
          <Command loop className="flex flex-col">
            <Command.Input
              value={search}
              onValueChange={setSearch}
              placeholder={t("tags.search")}
              onKeyDown={(e) => {
                if (e.key === "Enter" && allowCreate && trimmed && !exists && !tags.some((x) => x.name.toLowerCase().includes(trimmed.toLowerCase()))) {
                  e.preventDefault();
                  createTag();
                }
              }}
              className="h-9 border-b border-border bg-transparent px-3 text-base text-fg outline-none placeholder:text-fg-subtle"
            />
            <Command.List className="max-h-64 overflow-y-auto p-1">
              <Command.Empty className="px-2 py-3 text-center text-sm text-fg-subtle">{t("tags.none")}</Command.Empty>
              {tags.map((tag) => (
                <Command.Item
                  key={tag.id}
                  value={tag.name}
                  onSelect={() => toggle(tag.id)}
                  className="flex cursor-default items-center gap-2 rounded-md px-2 py-1.5 text-base text-fg data-[selected=true]:bg-surface-hover"
                >
                  <span className="size-2.5 shrink-0 rounded-full" style={{ backgroundColor: tag.color }} />
                  <span className="flex-1 truncate">{tag.name}</span>
                  {value.includes(tag.id) ? <Check className="size-3.5 text-primary" /> : null}
                </Command.Item>
              ))}
              {allowCreate && trimmed && !exists ? (
                <Command.Item
                  value={`__create ${trimmed}`}
                  onSelect={createTag}
                  className="flex cursor-default items-center gap-2 rounded-md px-2 py-1.5 text-base text-primary data-[selected=true]:bg-primary-soft"
                >
                  <TagIcon className="size-3.5" />
                  <span className="truncate">{t("tags.create", { name: trimmed })}</span>
                </Command.Item>
              ) : null}
            </Command.List>
          </Command>
        </PopoverContent>
      </Popover>
    </div>
  );
}
