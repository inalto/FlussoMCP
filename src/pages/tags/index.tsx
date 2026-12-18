import { useMemo, useState } from "react";
import { BookOpen, Ellipsis, Folder, Lock, Mail, Pencil, Plus, SearchX, Send, Tag as TagIcon, Trash2, Wrench, type LucideIcon } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useHotkey } from "@/lib/hooks";
import { useApiKeys, useApiMutation, useGuidelines, useTags } from "@/lib/api/hooks";
import type { Selector, TagUsage, TagWithUsage } from "@/lib/api/types";
import {
  Button,
  Card,
  ConfirmDialog,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  EmptyState,
  ErrorState,
  IconButton,
  PageHeader,
  SearchInput,
  SegmentedControl,
  Skeleton,
  TagChip,
  Tooltip,
  toast,
} from "@/components/ui";
import { TagDialog } from "./TagDialog";
import { TAG_PALETTE, tagsMessages, type TagsKey } from "./messages";

type SortKey = "name" | "usage";
type UsageKind = "tools" | "mail_accounts" | "folders" | "telegram_chats" | "guidelines";

const USAGE_ICONS: Record<UsageKind, LucideIcon> = { tools: Wrench, mail_accounts: Mail, folders: Folder, telegram_chats: Send, guidelines: BookOpen };
const USAGE_KINDS: UsageKind[] = ["tools", "mail_accounts", "folders", "telegram_chats", "guidelines"];

const selectorUses = (s: Selector, id: string) => s.mode === "tags" && s.ids.includes(id);

export default function TagsPage() {
  const { t } = useT();
  const lt = useLocalT(tagsMessages);
  const query = useTags();
  const tags = useMemo(() => query.data ?? [], [query.data]);

  const [search, setSearch] = useState("");
  const [sort, setSort] = useState<SortKey>("name");
  const [dialogOpen, setDialogOpen] = useState(false);
  const [editing, setEditing] = useState<TagWithUsage | null>(null);
  const [deleting, setDeleting] = useState<TagWithUsage | null>(null);
  const remove = useApiMutation("tag_delete");

  const plural = (base: string, n: number) => lt(`${base}_${n === 1 ? "one" : "other"}` as TagsKey, { count: n });

  const openNew = () => {
    setEditing(null);
    setDialogOpen(true);
  };
  const openEdit = (tag: TagWithUsage) => {
    setEditing(tag);
    setDialogOpen(true);
  };
  useHotkey("n", openNew, { enabled: !dialogOpen && !deleting });

  const visible = useMemo(() => {
    const q = search.trim().toLowerCase();
    const list = tags.filter((x) => !q || x.name.toLowerCase().includes(q) || (x.description ?? "").toLowerCase().includes(q));
    return list.sort((a, b) => {
      if (sort === "usage" && b.usage.total !== a.usage.total) return b.usage.total - a.usage.total;
      return a.name.localeCompare(b.name);
    });
  }, [tags, search, sort]);

  return (
    <div className="flex h-full flex-col">
      <PageHeader
        title={t("nav.tags")}
        description={lt("subtitle")}
        actions={
          <Button variant="primary" icon={<Plus />} shortcut="N" onClick={openNew}>
            {lt("add")}
          </Button>
        }
      />
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex max-w-4xl flex-col gap-4 px-6 py-5">
          {query.isLoading ? (
            <Card className="divide-y divide-border">
              {[0, 1, 2, 3].map((i) => (
                <div key={i} className="flex items-center gap-4 px-4 py-3.5">
                  <Skeleton className="h-5 w-24 rounded-full" />
                  <Skeleton className="h-3 w-56" />
                </div>
              ))}
            </Card>
          ) : query.isError ? (
            <ErrorState error={query.error} onRetry={() => void query.refetch()} />
          ) : tags.length === 0 ? (
            <EmptyState
              icon={<TagIcon />}
              title={lt("emptyTitle")}
              description={lt("emptyBody")}
              actions={
                <Button variant="primary" icon={<Plus />} onClick={openNew}>
                  {lt("emptyAction")}
                </Button>
              }
            />
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-3">
                <SearchInput value={search} onValueChange={setSearch} placeholder={lt("search")} aria-label={lt("search")} clearLabel={lt("clearSearch")} className="w-64" />
                <SegmentedControl
                  aria-label={lt("sort")}
                  size="sm"
                  value={sort}
                  onValueChange={setSort}
                  options={[
                    { value: "name", label: lt("sort.name") },
                    { value: "usage", label: lt("sort.usage") },
                  ]}
                />
                <span className="ml-auto text-sm text-fg-subtle tabular">{plural("summary", visible.length)}</span>
              </div>

              {visible.length === 0 ? (
                <EmptyState size="sm" icon={<SearchX />} title={lt("noResults", { query: search.trim() })} description={lt("noResultsHint")} />
              ) : (
                <Card>
                  <ul className="divide-y divide-border">
                    {visible.map((tag) => (
                      <TagRow key={tag.id} tag={tag} plural={plural} onEdit={() => openEdit(tag)} onDelete={() => setDeleting(tag)} />
                    ))}
                  </ul>
                </Card>
              )}
              <p className="flex items-start gap-2 text-sm text-fg-subtle">
                <Lock className="mt-0.5 size-3.5 shrink-0" />
                {lt("builtinHint")}
              </p>
            </>
          )}
        </div>
      </div>

      <TagDialog
        open={dialogOpen}
        onOpenChange={setDialogOpen}
        tag={editing}
        existing={tags}
        suggestedColor={TAG_PALETTE[tags.length % TAG_PALETTE.length].color}
      />

      <DeleteTagDialog
        tag={deleting}
        plural={plural}
        onClose={() => setDeleting(null)}
        onConfirm={async (tag) => {
          try {
            await remove.mutateAsync({ id: tag.id });
            toast.success(lt("del.done", { name: tag.name }));
          } catch (e) {
            toast.error(t("common.deleteError"), { description: errorMessage(e) });
            throw e;
          }
        }}
      />
    </div>
  );
}

type Plural = (base: string, n: number) => string;

function TagRow({ tag, plural, onEdit, onDelete }: { tag: TagWithUsage; plural: Plural; onEdit: () => void; onDelete: () => void }) {
  const lt = useLocalT(tagsMessages);
  const { t } = useT();
  return (
    <li className="group flex items-center gap-4 px-4 py-3 transition-colors hover:bg-surface-hover">
      <div className="flex w-52 shrink-0 flex-col items-start gap-1">
        <button type="button" onClick={onEdit} className="max-w-full rounded-full" aria-label={`${t("common.edit")} ${tag.name}`}>
          <TagChip name={tag.name} color={tag.color} />
        </button>
        {tag.builtin ? (
          <span className="inline-flex items-center gap-1 text-2xs font-medium tracking-wide text-fg-subtle uppercase">
            <Lock className="size-2.5" />
            {lt("builtin")}
          </span>
        ) : null}
      </div>
      <p className={cn("min-w-0 flex-1 truncate text-base", tag.description ? "text-fg-muted" : "text-fg-faint")}>{tag.description ?? lt("noDescription")}</p>
      <UsageCounts usage={tag.usage} plural={plural} />
      <div className="flex shrink-0 items-center gap-0.5">
        <IconButton label={lt("edit")} icon={<Pencil />} size="sm" onClick={onEdit} />
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <IconButton label={lt("actions", { name: tag.name })} icon={<Ellipsis />} size="sm" noTooltip />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            <DropdownMenuItem icon={<Pencil />} onSelect={onEdit}>
              {lt("edit")}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem icon={<Trash2 />} destructive disabled={tag.builtin} description={tag.builtin ? lt("deleteBuiltin") : undefined} onSelect={onDelete}>
              {lt("delete")}
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </div>
    </li>
  );
}

function UsageCounts({ usage, plural }: { usage: TagUsage; plural: Plural }) {
  const lt = useLocalT(tagsMessages);
  if (usage.total === 0) return <span className="w-48 shrink-0 text-right text-sm text-fg-faint">{lt("unused")}</span>;
  return (
    <div className="flex w-48 shrink-0 items-center justify-end gap-3" role="group">
      {USAGE_KINDS.map((kind) => {
        const n = usage[kind];
        const Icon = USAGE_ICONS[kind];
        const label = plural(`used.${kind}`, n);
        return (
          <Tooltip key={kind} content={label}>
            <span
              role="img"
              aria-label={label}
              className={cn("inline-flex w-7 items-center justify-end gap-1 font-display text-sm tabular", n > 0 ? "text-fg-muted" : "text-fg-faint/60")}
            >
              <Icon className="size-3.5" aria-hidden />
              {n}
            </span>
          </Tooltip>
        );
      })}
    </div>
  );
}

function DeleteTagDialog({ tag, plural, onClose, onConfirm }: { tag: TagWithUsage | null; plural: Plural; onClose: () => void; onConfirm: (tag: TagWithUsage) => Promise<void> }) {
  const lt = useLocalT(tagsMessages);
  const { data: guidelines = [] } = useGuidelines();
  const { data: keys = [] } = useApiKeys();

  const impact = useMemo(() => {
    if (!tag) return { onlyGuidelines: 0, keys: 0 };
    const onlyGuidelines = guidelines.filter((g) => g.scope === "tags" && g.tag_ids.length === 1 && g.tag_ids[0] === tag.id).length;
    const keyCount = keys.filter(
      (k) => !k.revoked_at && (selectorUses(k.scopes.tools, tag.id) || selectorUses(k.scopes.mail_accounts, tag.id) || selectorUses(k.scopes.folders, tag.id) || selectorUses(k.scopes.telegram.chats, tag.id)),
    ).length;
    return { onlyGuidelines, keys: keyCount };
  }, [guidelines, keys, tag]);

  const kinds = tag ? USAGE_KINDS.filter((k) => tag.usage[k] > 0) : [];

  return (
    <ConfirmDialog
      open={!!tag}
      onOpenChange={(o) => !o && onClose()}
      title={lt("del.title", { name: tag?.name ?? "" })}
      description={lt("del.body")}
      confirmLabel={lt("del.confirm")}
      onConfirm={async () => {
        if (tag) await onConfirm(tag);
      }}
    >
      {tag ? (
        <div className="flex flex-col gap-2.5 text-sm">
          <TagChip name={tag.name} color={tag.color} className="self-start" />
          {kinds.length === 0 && impact.keys === 0 ? (
            <p className="text-fg-muted">{lt("del.unused")}</p>
          ) : (
            <>
              {kinds.length > 0 ? (
                <div className="rounded-md border border-border bg-surface-2 px-3 py-2.5">
                  <p className="mb-1.5 text-xs font-medium text-fg-subtle">{lt("del.loses")}</p>
                  <ul className="flex flex-col gap-1">
                    {kinds.map((kind) => {
                      const Icon = USAGE_ICONS[kind];
                      return (
                        <li key={kind} className="flex items-center gap-2 text-fg">
                          <Icon className="size-3.5 text-fg-subtle" aria-hidden />
                          {plural(`used.${kind}`, tag.usage[kind])}
                        </li>
                      );
                    })}
                  </ul>
                </div>
              ) : null}
              {impact.onlyGuidelines > 0 ? <Warn>{plural("del.guidelines", impact.onlyGuidelines)}</Warn> : null}
              {impact.keys > 0 ? <Warn>{plural("del.keys", impact.keys)}</Warn> : null}
            </>
          )}
        </div>
      ) : null}
    </ConfirmDialog>
  );
}

function Warn({ children }: { children: string }) {
  return <p className="rounded-md bg-pending-soft px-3 py-2 text-pending-fg">{children}</p>;
}
