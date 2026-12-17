import { useMemo, useState } from "react";
import { DndContext, KeyboardSensor, PointerSensor, closestCenter, useSensor, useSensors, type DragEndEvent } from "@dnd-kit/core";
import { SortableContext, arrayMove, sortableKeyboardCoordinates, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, Ellipsis, FolderPlus, GripVertical, Pencil, Plus, PlugZap, Trash2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage, invoke } from "@/lib/api";
import { useHotkey } from "@/lib/hooks";
import { qk, useApiMutation, useCategories, useFolders, useTags } from "@/lib/api/hooks";
import type { Category, Folder, FolderProvider } from "@/lib/api/types";
import {
  Badge,
  Button,
  Card,
  ConfirmDialog,
  Dialog,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  EmptyState,
  ErrorState,
  FormField,
  IconButton,
  PageHeader,
  Select,
  Skeleton,
  StatusDot,
  Switch,
  TagList,
  toast,
} from "@/components/ui";
import { CategoryDialog } from "./CategoryDialog";
import { FolderDialog } from "./FolderDialog";
import { PROVIDER_ICONS, categoryIcon, folderLocation, folderToInput } from "./helpers";
import { foldersMessages, type FoldersKey } from "./messages";

export default function FoldersPage() {
  const { t } = useT();
  const lt = useLocalT(foldersMessages);
  const client = useQueryClient();
  const categoriesQuery = useCategories();
  const foldersQuery = useFolders();
  const categories = useMemo(() => categoriesQuery.data ?? [], [categoriesQuery.data]);
  const folders = useMemo(() => foldersQuery.data ?? [], [foldersQuery.data]);

  const [folderOpen, setFolderOpen] = useState(false);
  const [editingFolder, setEditingFolder] = useState<Folder | null>(null);
  const [newProvider, setNewProvider] = useState<FolderProvider | null>(null);
  const [newCategoryId, setNewCategoryId] = useState<string | null>(null);
  const [categoryOpen, setCategoryOpen] = useState(false);
  const [editingCategory, setEditingCategory] = useState<Category | null>(null);
  const [removingFolder, setRemovingFolder] = useState<Folder | null>(null);
  const [deletingCategory, setDeletingCategory] = useState<Category | null>(null);
  const [testing, setTesting] = useState<Set<string>>(new Set());

  const reorder = useApiMutation("categories_reorder");
  const setEnabled = useApiMutation("folder_set_enabled");
  const deleteFolder = useApiMutation("folder_delete");
  const testFolder = useApiMutation("folder_test");

  const plural = (n: number) => lt(`summary_${n === 1 ? "one" : "other"}` as FoldersKey, { count: n });

  const byCategory = useMemo(() => {
    const map = new Map<string, Folder[]>();
    for (const f of folders) map.set(f.category_id, [...(map.get(f.category_id) ?? []), f]);
    for (const list of map.values()) list.sort((a, b) => a.name.localeCompare(b.name));
    return map;
  }, [folders]);
  const orphans = useMemo(() => folders.filter((f) => !categories.some((c) => c.id === f.category_id)), [folders, categories]);

  const openNewFolder = (provider: FolderProvider | null = null, categoryId: string | null = null) => {
    setEditingFolder(null);
    setNewProvider(provider);
    setNewCategoryId(categoryId);
    setFolderOpen(true);
  };
  const openEditFolder = (f: Folder) => {
    setEditingFolder(f);
    setNewProvider(null);
    setFolderOpen(true);
  };
  const openNewCategory = () => {
    setEditingCategory(null);
    setCategoryOpen(true);
  };

  const anyDialog = folderOpen || categoryOpen || !!removingFolder || !!deletingCategory;
  useHotkey("n", () => openNewFolder(), { enabled: !anyDialog });

  // ---------------------------------------------------------------- ordering
  const sensors = useSensors(useSensor(PointerSensor, { activationConstraint: { distance: 6 } }), useSensor(KeyboardSensor, { coordinateGetter: sortableKeyboardCoordinates }));
  const persistOrder = (ids: string[]) => {
    // Show the new order immediately; the server answer replaces it.
    client.setQueryData<Category[]>(qk.categories, (old) => (old ? ids.map((id, i) => ({ ...(old.find((c) => c.id === id) as Category), sort: i })) : old));
    reorder.mutate(
      { ids },
      {
        onSuccess: (list) => client.setQueryData(qk.categories, list),
        onError: (e) => {
          void client.invalidateQueries({ queryKey: qk.categories });
          toast.error(lt("reorderFailed"), { description: errorMessage(e) });
        },
      },
    );
  };
  const onDragEnd = (e: DragEndEvent) => {
    const { active, over } = e;
    if (!over || active.id === over.id) return;
    const ids = categories.map((c) => c.id);
    const from = ids.indexOf(String(active.id));
    const to = ids.indexOf(String(over.id));
    if (from < 0 || to < 0) return;
    persistOrder(arrayMove(ids, from, to));
  };
  const move = (id: string, delta: -1 | 1) => {
    const ids = categories.map((c) => c.id);
    const from = ids.indexOf(id);
    const to = from + delta;
    if (from < 0 || to < 0 || to >= ids.length) return;
    persistOrder(arrayMove(ids, from, to));
  };

  // ---------------------------------------------------------------- folder actions
  const runTest = async (f: Folder) => {
    setTesting((s) => new Set(s).add(f.id));
    try {
      const res = await testFolder.mutateAsync({ id: f.id });
      if (res.ok) toast.success(lt("testOk", { name: f.name }), { description: res.details.join(" · ") || res.message });
      else toast.error(lt("testFail", { name: f.name }), { description: res.message });
    } catch (e) {
      toast.error(lt("testFail", { name: f.name }), { description: errorMessage(e) });
    } finally {
      setTesting((s) => {
        const next = new Set(s);
        next.delete(f.id);
        return next;
      });
    }
  };

  const toggle = (f: Folder, enabled: boolean) =>
    setEnabled.mutate(
      { id: f.id, enabled },
      {
        onSuccess: () => toast.info(enabled ? lt("enabledOn", { name: f.name }) : lt("enabledOff", { name: f.name })),
        onError: (e) => toast.error(lt("toggleFailed"), { description: errorMessage(e) }),
      },
    );

  const loading = categoriesQuery.isLoading || foldersQuery.isLoading;
  const error = categoriesQuery.error ?? foldersQuery.error;
  const noContent = folders.length === 0;

  return (
    <div className="flex h-full flex-col">
      <PageHeader
        title={t("nav.folders")}
        description={lt("subtitle")}
        actions={
          <>
            <Button variant="secondary" icon={<FolderPlus />} onClick={openNewCategory}>
              {lt("addCategory")}
            </Button>
            <Button variant="primary" icon={<Plus />} shortcut="N" onClick={() => openNewFolder()}>
              {lt("add")}
            </Button>
          </>
        }
      />
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex max-w-4xl flex-col gap-6 px-6 py-5">
          {loading ? (
            <>
              <FolderSkeleton />
              <FolderSkeleton />
            </>
          ) : error ? (
            <ErrorState error={error} onRetry={() => void Promise.all([categoriesQuery.refetch(), foldersQuery.refetch()])} />
          ) : (
            <>
              {noContent ? <EmptyFolders onPick={(p) => openNewFolder(p)} /> : null}

              <DndContext sensors={sensors} collisionDetection={closestCenter} onDragEnd={onDragEnd}>
                <SortableContext items={categories.map((c) => c.id)} strategy={verticalListSortingStrategy}>
                  <div className="flex flex-col gap-6">
                    {categories.map((c, i) => (
                      <CategorySection
                        key={c.id}
                        category={c}
                        folders={byCategory.get(c.id) ?? []}
                        first={i === 0}
                        last={i === categories.length - 1}
                        plural={plural}
                        testing={testing}
                        onAdd={() => openNewFolder(null, c.id)}
                        onEditCategory={() => {
                          setEditingCategory(c);
                          setCategoryOpen(true);
                        }}
                        onDeleteCategory={() => setDeletingCategory(c)}
                        onMove={(d) => move(c.id, d)}
                        onEdit={openEditFolder}
                        onTest={(f) => void runTest(f)}
                        onRemove={setRemovingFolder}
                        onToggle={toggle}
                      />
                    ))}
                  </div>
                </SortableContext>
              </DndContext>

              {orphans.length > 0 ? (
                <section className="flex flex-col gap-2.5">
                  <h2 className="font-display text-md font-bold text-fg">{lt("noCategory")}</h2>
                  <Card>
                    <ul className="divide-y divide-border">
                      {orphans.map((f) => (
                        <FolderRow key={f.id} folder={f} testing={testing.has(f.id)} onEdit={() => openEditFolder(f)} onTest={() => void runTest(f)} onRemove={() => setRemovingFolder(f)} onToggle={(v) => toggle(f, v)} />
                      ))}
                    </ul>
                  </Card>
                </section>
              ) : null}
            </>
          )}
        </div>
      </div>

      <FolderDialog open={folderOpen} onOpenChange={setFolderOpen} folder={editingFolder} initialProvider={newProvider} initialCategoryId={newCategoryId} />
      <CategoryDialog open={categoryOpen} onOpenChange={setCategoryOpen} category={editingCategory} existing={categories} />

      <ConfirmDialog
        open={!!removingFolder}
        onOpenChange={(o) => !o && setRemovingFolder(null)}
        title={lt("rm.title", { name: removingFolder?.name ?? "" })}
        description={lt("rm.body")}
        confirmLabel={lt("rm.confirm")}
        onConfirm={async () => {
          if (!removingFolder) return;
          try {
            await deleteFolder.mutateAsync({ id: removingFolder.id });
            toast.success(lt("rm.done", { name: removingFolder.name }));
          } catch (e) {
            toast.error(t("common.deleteError"), { description: errorMessage(e) });
            throw e;
          }
        }}
      />

      <DeleteCategoryDialog
        category={deletingCategory}
        categories={categories}
        folders={deletingCategory ? (byCategory.get(deletingCategory.id) ?? []) : []}
        onClose={() => setDeletingCategory(null)}
      />
    </div>
  );
}

// -------------------------------------------------------------------------------------------
// Empty and loading states
// -------------------------------------------------------------------------------------------

function EmptyFolders({ onPick }: { onPick: (p: FolderProvider) => void }) {
  const lt = useLocalT(foldersMessages);
  const items: { provider: FolderProvider; title: FoldersKey; hint: FoldersKey }[] = [
    { provider: "local", title: "emptyLocal", hint: "emptyLocalHint" },
    { provider: "webdav", title: "emptyWebdav", hint: "emptyWebdavHint" },
    { provider: "gdrive", title: "emptyGdrive", hint: "emptyGdriveHint" },
  ];
  return (
    <div className="flex flex-col items-center">
      <EmptyState icon={<FolderPlus />} title={lt("emptyTitle")} description={lt("emptyBody")} />
      <div className="grid w-full max-w-2xl grid-cols-1 gap-3 sm:grid-cols-3">
        {items.map((it) => {
          const Icon = PROVIDER_ICONS[it.provider];
          return (
            <button
              key={it.provider}
              type="button"
              onClick={() => onPick(it.provider)}
              className="flex flex-col items-start gap-3 rounded-xl border border-border bg-surface p-4 text-left shadow-xs transition-[border-color,background-color] hover:border-primary/50 hover:bg-surface-hover focus-visible:border-primary"
            >
              <span className="flex size-10 items-center justify-center rounded-lg bg-primary-soft text-primary-soft-fg">
                <Icon className="size-5" />
              </span>
              <span>
                <span className="block font-display text-md font-bold text-fg">{lt(it.title)}</span>
                <span className="mt-0.5 block text-sm text-fg-subtle">{lt(it.hint)}</span>
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

function FolderSkeleton() {
  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex items-center gap-3">
        <Skeleton className="size-8 rounded-lg" />
        <Skeleton className="h-4 w-32" />
      </div>
      <Card className="divide-y divide-border">
        {[0, 1].map((i) => (
          <div key={i} className="flex items-center gap-4 px-4 py-3.5">
            <Skeleton className="size-9 rounded-lg" />
            <div className="flex flex-1 flex-col gap-2">
              <Skeleton className="h-4 w-40" />
              <Skeleton className="h-3 w-72" />
            </div>
          </div>
        ))}
      </Card>
    </div>
  );
}

// -------------------------------------------------------------------------------------------
// Category section
// -------------------------------------------------------------------------------------------

interface CategorySectionProps {
  category: Category;
  folders: Folder[];
  first: boolean;
  last: boolean;
  plural: (n: number) => string;
  testing: Set<string>;
  onAdd: () => void;
  onEditCategory: () => void;
  onDeleteCategory: () => void;
  onMove: (delta: -1 | 1) => void;
  onEdit: (f: Folder) => void;
  onTest: (f: Folder) => void;
  onRemove: (f: Folder) => void;
  onToggle: (f: Folder, enabled: boolean) => void;
}

function CategorySection({ category, folders, first, last, plural, testing, onAdd, onEditCategory, onDeleteCategory, onMove, onEdit, onTest, onRemove, onToggle }: CategorySectionProps) {
  const lt = useLocalT(foldersMessages);
  const { attributes, listeners, setNodeRef, setActivatorNodeRef, transform, transition, isDragging } = useSortable({ id: category.id });
  const Icon = categoryIcon(category.icon);
  return (
    <section
      ref={setNodeRef}
      style={{ transform: CSS.Transform.toString(transform), transition }}
      className={cn("flex flex-col gap-2.5", isDragging && "relative z-10 opacity-90 drop-shadow-lg")}
      aria-label={category.name}
    >
      <div className="group/cat flex items-center gap-2.5">
        <button
          type="button"
          ref={setActivatorNodeRef}
          {...attributes}
          {...listeners}
          aria-label={lt("dragHandle", { name: category.name })}
          title={lt("dropHint")}
          className="-ml-1.5 flex size-6 cursor-grab touch-none items-center justify-center rounded text-fg-faint hover:bg-surface-hover hover:text-fg-muted focus-visible:text-fg active:cursor-grabbing"
        >
          <GripVertical className="size-4" />
        </button>
        <span className="flex size-8 shrink-0 items-center justify-center rounded-lg" style={{ color: category.color, backgroundColor: `color-mix(in srgb, ${category.color} 14%, transparent)` }}>
          <Icon className="size-4" />
        </span>
        <h2 className="min-w-0 truncate font-display text-md font-bold text-fg">{category.name}</h2>
        <span className="text-sm text-fg-subtle tabular">{plural(folders.length)}</span>
        <div className="ml-auto flex items-center gap-1">
          <Button variant="ghost" size="sm" icon={<Plus />} onClick={onAdd}>
            {lt("addHere")}
          </Button>
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <IconButton label={lt("catActions", { name: category.name })} icon={<Ellipsis />} size="sm" noTooltip />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem icon={<Pencil />} onSelect={onEditCategory}>
                {lt("catEdit")}
              </DropdownMenuItem>
              <DropdownMenuItem icon={<ArrowUp />} disabled={first} onSelect={() => onMove(-1)}>
                {lt("catMoveUp")}
              </DropdownMenuItem>
              <DropdownMenuItem icon={<ArrowDown />} disabled={last} onSelect={() => onMove(1)}>
                {lt("catMoveDown")}
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem icon={<Trash2 />} destructive onSelect={onDeleteCategory}>
                {lt("catDelete")}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>

      {folders.length === 0 ? (
        <button
          type="button"
          onClick={onAdd}
          className="flex items-center justify-center gap-2 rounded-xl border border-dashed border-border-strong px-4 py-5 text-sm text-fg-subtle transition-colors hover:border-primary/50 hover:bg-surface-hover hover:text-fg"
        >
          <Plus className="size-4" />
          {lt("emptyCategory")} <span className="font-medium text-primary">{lt("add")}</span>
        </button>
      ) : (
        <Card>
          <ul className="divide-y divide-border">
            {folders.map((f) => (
              <FolderRow key={f.id} folder={f} testing={testing.has(f.id)} onEdit={() => onEdit(f)} onTest={() => onTest(f)} onRemove={() => onRemove(f)} onToggle={(v) => onToggle(f, v)} />
            ))}
          </ul>
        </Card>
      )}
    </section>
  );
}

// -------------------------------------------------------------------------------------------
// Folder row
// -------------------------------------------------------------------------------------------

interface FolderRowProps {
  folder: Folder;
  testing: boolean;
  onEdit: () => void;
  onTest: () => void;
  onRemove: () => void;
  onToggle: (enabled: boolean) => void;
}

function FolderRow({ folder: f, testing, onEdit, onTest, onRemove, onToggle }: FolderRowProps) {
  const lt = useLocalT(foldersMessages);
  const { t } = useT();
  const { data: tags } = useTags();
  const Icon = PROVIDER_ICONS[f.provider];
  const missingCredential = f.provider !== "local" && !f.secret_ref;
  return (
    <li className={cn("flex items-start gap-3.5 px-4 py-3.5 transition-colors hover:bg-surface-hover", !f.enabled && "bg-surface-2")}>
      <span className={cn("flex size-9 shrink-0 items-center justify-center rounded-lg bg-primary-soft text-primary-soft-fg", !f.enabled && "opacity-60")}>
        <Icon className="size-[18px]" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <button type="button" onClick={onEdit} className="max-w-full truncate rounded text-base font-semibold text-fg hover:text-primary">
            {f.name}
          </button>
          <Badge size="sm" tone={f.access === "read_write" ? "primary" : "neutral"}>
            {lt(`access.${f.access}` as FoldersKey)}
          </Badge>
          <span className="text-xs text-fg-subtle">{lt(`provider.${f.provider}` as FoldersKey)}</span>
          {!f.enabled ? (
            <Badge size="sm" tone="outline">
              {lt("disabled")}
            </Badge>
          ) : null}
        </div>
        <p className="selectable mt-0.5 truncate font-mono text-xs text-fg-subtle" title={folderLocation(f)}>
          {folderLocation(f)}
        </p>
        {missingCredential ? (
          <p className="mt-1 flex items-center gap-1.5 text-sm text-pending-fg">
            <StatusDot tone="pending" />
            {lt("noCredential")}
          </p>
        ) : f.provider === "gdrive" && f.config.account_email ? (
          <p className="mt-1 flex items-center gap-1.5 text-sm text-fg-subtle">
            <StatusDot tone="success" />
            {lt("connectedAs", { email: f.config.account_email })}
          </p>
        ) : null}
        {f.tag_ids.length > 0 ? (
          <div className="mt-2">
            <TagList ids={f.tag_ids} tags={tags} max={5} />
          </div>
        ) : null}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">
        <Switch size="sm" checked={f.enabled} onCheckedChange={onToggle} aria-label={lt("enabledToggle", { name: f.name })} />
        <IconButton label={lt("test")} icon={<PlugZap />} size="sm" onClick={onTest} loading={testing} disabled={!f.enabled} />
        <IconButton label={t("common.edit")} icon={<Pencil />} size="sm" onClick={onEdit} />
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <IconButton label={lt("actions", { name: f.name })} icon={<Ellipsis />} size="sm" noTooltip />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem icon={<Pencil />} onSelect={onEdit}>
              {lt("edit")}
            </DropdownMenuItem>
            <DropdownMenuItem icon={<PlugZap />} onSelect={onTest}>
              {lt("test")}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem icon={<Trash2 />} destructive onSelect={onRemove}>
              {lt("remove")}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </li>
  );
}

// -------------------------------------------------------------------------------------------
// Delete category (moves its folders first when needed)
// -------------------------------------------------------------------------------------------

function DeleteCategoryDialog({ category, categories, folders, onClose }: { category: Category | null; categories: Category[]; folders: Folder[]; onClose: () => void }) {
  const lt = useLocalT(foldersMessages);
  const { t } = useT();
  const del = useApiMutation("category_delete");
  const client = useQueryClient();
  const [target, setTarget] = useState<string>("");

  const others = categories.filter((c) => c.id !== category?.id);
  const chosen = target && others.some((c) => c.id === target) ? target : (others[0]?.id ?? "");

  if (category && folders.length === 0) {
    return (
      <ConfirmDialog
        open
        onOpenChange={(o) => !o && onClose()}
        title={lt("catDel.title", { name: category.name })}
        description={lt("catDel.body")}
        confirmLabel={lt("catDel.confirm")}
        onConfirm={async () => {
          try {
            await del.mutateAsync({ id: category.id });
            toast.success(lt("catDel.done", { name: category.name }));
          } catch (e) {
            toast.error(t("common.deleteError"), { description: errorMessage(e) });
            throw e;
          }
        }}
      />
    );
  }

  const moveAndDelete = async () => {
    if (!category || !chosen) return;
    try {
      for (const f of folders) await invoke("folder_update", { id: f.id, input: folderToInput(f, { category_id: chosen }) });
      await client.invalidateQueries({ queryKey: qk.folders });
      await del.mutateAsync({ id: category.id });
      toast.success(lt("catDel.done", { name: category.name }));
      onClose();
    } catch (e) {
      toast.error(lt("catMove.failed"), { description: errorMessage(e) });
    }
  };

  return (
    <Dialog
      open={!!category}
      onOpenChange={(o) => !o && onClose()}
      size="sm"
      title={lt("catMove.title", { name: category?.name ?? "" })}
      description={lt(`catMove.body_${folders.length === 1 ? "one" : "other"}` as FoldersKey, { count: folders.length })}
      footer={
        <>
          <Button variant="secondary" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="danger" disabled={!chosen} loading={del.isPending} onClick={() => void moveAndDelete()}>
            {lt("catMove.confirm")}
          </Button>
        </>
      }
    >
      {others.length === 0 ? (
        <p className="text-base text-fg-muted">{lt("catMove.none")}</p>
      ) : (
        <FormField label={lt("catMove.to")} htmlFor="move-target">
          <Select id="move-target" value={chosen} onValueChange={setTarget} options={others.map((c) => ({ value: c.id, label: c.name }))} />
        </FormField>
      )}
    </Dialog>
  );
}
