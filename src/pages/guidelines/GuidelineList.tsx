import { useMemo, type KeyboardEvent } from "react";
import {
  DndContext,
  KeyboardSensor,
  PointerSensor,
  closestCenter,
  useSensor,
  useSensors,
  type Announcements,
  type DragEndEvent,
} from "@dnd-kit/core";
import { SortableContext, arrayMove, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { GripVertical } from "lucide-react";
import { cn } from "@/lib/cn";
import { useLocalT } from "@/i18n";
import type { Guideline } from "@/lib/api/types";
import { Badge, Switch, TagList } from "@/components/ui";
import { messages } from "./messages";

export interface GuidelineListProps {
  items: Guideline[];
  tags: { id: string; name: string; color: string }[] | undefined;
  selectedId: string | null;
  onSelect: (id: string) => void;
  onReorder: (ids: string[], movedId: string) => void;
  onToggle: (id: string, enabled: boolean) => void;
}

export function GuidelineList({ items, tags, selectedId, onSelect, onReorder, onToggle }: GuidelineListProps) {
  const lt = useLocalT(messages);
  const sensors = useSensors(
    useSensor(PointerSensor, { activationConstraint: { distance: 4 } }),
    useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }),
  );
  const ids = useMemo(() => items.map((g) => g.id), [items]);

  const titleOf = (id: string | number) => items.find((g) => g.id === id)?.title ?? "";
  const posOf = (id: string | number) => ids.indexOf(String(id)) + 1;
  const announcements: Announcements = {
    onDragStart: ({ active }) => lt("dnd.pickup", { title: titleOf(active.id), pos: posOf(active.id), total: ids.length }),
    onDragOver: ({ active, over }) => (over ? lt("dnd.over", { title: titleOf(active.id), pos: posOf(over.id), total: ids.length }) : undefined),
    onDragEnd: ({ active, over }) => lt("dnd.drop", { title: titleOf(active.id), pos: posOf(over?.id ?? active.id), total: ids.length }),
    onDragCancel: () => lt("dnd.cancel"),
  };

  const onDragEnd = ({ active, over }: DragEndEvent) => {
    if (!over || active.id === over.id) return;
    const from = ids.indexOf(String(active.id));
    const to = ids.indexOf(String(over.id));
    if (from < 0 || to < 0) return;
    onReorder(arrayMove(ids, from, to), String(active.id));
  };

  const moveBy = (id: string, delta: number) => {
    const from = ids.indexOf(id);
    const to = from + delta;
    if (from < 0 || to < 0 || to >= ids.length) return;
    onReorder(arrayMove(ids, from, to), id);
  };

  return (
    <DndContext
      sensors={sensors}
      collisionDetection={closestCenter}
      onDragEnd={onDragEnd}
      accessibility={{ announcements, screenReaderInstructions: { draggable: lt("dnd.instructions") } }}
    >
      <SortableContext items={ids} strategy={verticalListSortingStrategy}>
        <ul aria-label={lt("list.label")} className="flex flex-col gap-1.5">
          {items.map((g) => (
            <GuidelineRow
              key={g.id}
              guideline={g}
              tags={tags}
              selected={g.id === selectedId}
              onSelect={() => onSelect(g.id)}
              onToggle={(v) => onToggle(g.id, v)}
              onMove={(delta) => moveBy(g.id, delta)}
            />
          ))}
        </ul>
      </SortableContext>
    </DndContext>
  );
}

interface RowProps {
  guideline: Guideline;
  tags: GuidelineListProps["tags"];
  selected: boolean;
  onSelect: () => void;
  onToggle: (enabled: boolean) => void;
  onMove: (delta: number) => void;
}

function GuidelineRow({ guideline: g, tags, selected, onSelect, onToggle, onMove }: RowProps) {
  const lt = useLocalT(messages);
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({ id: g.id });

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
      e.preventDefault();
      e.stopPropagation();
      onMove(e.key === "ArrowUp" ? -1 : 1);
      // Keep focus on the control that was used after the list re-renders.
      const target = e.currentTarget as HTMLElement;
      requestAnimationFrame(() => target.isConnected && target.focus());
    }
  };

  return (
    <li
      ref={setNodeRef}
      style={{ transform: CSS.Translate.toString(transform ? { ...transform, x: 0 } : null), transition }}
      className={cn(
        "group relative flex items-stretch rounded-lg border bg-surface shadow-xs transition-colors",
        selected ? "border-primary/60 bg-primary-soft/40 ring-1 ring-primary/30" : "border-border hover:border-border-strong",
        isDragging && "z-10 shadow-lg ring-1 ring-primary/40",
      )}
    >
      <button
        type="button"
        ref={setActivatorNodeRef}
        {...attributes}
        {...listeners}
        onKeyDown={(e) => {
          onKeyDown(e);
          if (!e.defaultPrevented) listeners?.onKeyDown?.(e as never);
        }}
        aria-label={lt("row.handle", { title: g.title })}
        title={lt("row.handleHint")}
        className="flex w-6 shrink-0 cursor-grab touch-none items-center justify-center rounded-l-lg text-fg-faint hover:text-fg-muted focus-visible:text-fg active:cursor-grabbing"
      >
        <GripVertical className="size-4" />
      </button>
      <button
        type="button"
        onClick={onSelect}
        onKeyDown={onKeyDown}
        aria-current={selected ? "true" : undefined}
        className={cn("min-w-0 flex-1 py-2.5 pr-2 text-left", !g.enabled && "opacity-60")}
      >
        <span className="block truncate text-base font-medium text-fg">{g.title}</span>
        <span className="mt-0.5 block truncate text-sm text-fg-subtle">{g.body.replace(/\s+/g, " ")}</span>
        <span className="mt-1.5 flex flex-wrap items-center gap-1">
          {g.scope === "global" ? (
            <Badge size="sm" tone="primary">
              {lt("row.global")}
            </Badge>
          ) : (
            <TagList ids={g.tag_ids} tags={tags} max={3} />
          )}
          {!g.enabled ? <Badge size="sm">{lt("row.off")}</Badge> : null}
        </span>
      </button>
      <div className="flex shrink-0 items-start px-2.5 pt-3">
        <Switch size="sm" checked={g.enabled} onCheckedChange={onToggle} aria-label={lt("row.switch", { title: g.title })} />
      </div>
    </li>
  );
}
