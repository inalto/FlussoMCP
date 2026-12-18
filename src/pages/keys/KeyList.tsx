import { useState } from "react";
import { Ban, Clock, Code2, Ellipsis, KeyRound, Plus, Send, ShieldAlert, ShieldCheck, Trash2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiKeys, useApiMutation } from "@/lib/api/hooks";
import type { ApiKey } from "@/lib/api/types";
import { formatDate, formatRelative } from "@/lib/format";
import { useNow } from "@/lib/hooks";
import {
  Badge,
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
  Skeleton,
  toast,
} from "@/components/ui";
import { daysLeft, keyStatus, useScopeSummary } from "./scopes";
import { messages } from "./messages";

export interface KeyListProps {
  onNew: () => void;
  onUseInSnippets: (key: ApiKey) => void;
}

export function KeyList({ onNew, onUseInSnippets }: KeyListProps) {
  const { t, language } = useT();
  const lt = useLocalT(messages);
  const now = useNow(30_000);
  const query = useApiKeys();
  const summarize = useScopeSummary();
  const [toRevoke, setToRevoke] = useState<ApiKey | null>(null);
  const [toDelete, setToDelete] = useState<ApiKey | null>(null);

  const revoke = useApiMutation("api_key_revoke", {
    onSuccess: () => toast.success(lt("keys.revoked")),
    onError: (e) => toast.error(lt("keys.revokeFailed"), { description: errorMessage(e) }),
  });
  const remove = useApiMutation("api_key_delete", {
    onSuccess: () => toast.success(lt("keys.deleted")),
    onError: (e) => toast.error(t("common.deleteError"), { description: errorMessage(e) }),
  });

  if (query.isPending) {
    return (
      <Card className="divide-y divide-border">
        {[0, 1].map((i) => (
          <div key={i} className="p-4">
            <Skeleton className="h-5 w-48" />
            <Skeleton className="mt-2.5 h-4 w-72" />
          </div>
        ))}
      </Card>
    );
  }
  if (query.error) {
    return (
      <Card>
        <ErrorState error={query.error} onRetry={() => void query.refetch()} />
      </Card>
    );
  }

  const keys = [...query.data].sort((a, b) => {
    const rank = (k: ApiKey) => (keyStatus(k, now) === "active" ? 0 : 1);
    return rank(a) - rank(b) || b.created_at.localeCompare(a.created_at);
  });

  if (keys.length === 0) {
    return (
      <Card>
        <EmptyState
          icon={<KeyRound />}
          title={lt("keys.emptyTitle")}
          description={lt("keys.emptyBody")}
          actions={
            <Button variant="primary" icon={<Plus />} onClick={onNew}>
              {lt("keys.emptyAction")}
            </Button>
          }
        />
      </Card>
    );
  }

  return (
    <>
      <Card>
        <ul className="divide-y divide-border">
          {keys.map((key) => {
            const status = keyStatus(key, now);
            const left = daysLeft(key, now);
            const inactive = status !== "active";
            const lines = summarize(key.scopes);
            return (
              <li key={key.id} className="flex items-start gap-3.5 px-4 py-3.5" data-key={key.id}>
                <div
                  className={cn(
                    "mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-lg",
                    inactive ? "bg-neutral-soft text-neutral-fg" : "bg-primary-soft text-primary-soft-fg",
                  )}
                >
                  <KeyRound className="size-[18px]" />
                </div>
                <div className={cn("min-w-0 flex-1", inactive && "opacity-70")}>
                  <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
                    <h3 className="font-display text-md font-bold text-fg">{key.name}</h3>
                    {status === "active" ? (
                      left !== null && left <= 7 ? (
                        <Badge tone="pending" size="sm" icon={<Clock />}>
                          {lt("keys.status.soon", { days: Math.max(left, 1) })}
                        </Badge>
                      ) : (
                        <Badge tone="success" size="sm" dot>
                          {lt("keys.status.active")}
                        </Badge>
                      )
                    ) : (
                      <Badge tone={status === "revoked" ? "danger" : "neutral"} size="sm" icon={status === "revoked" ? <Ban /> : <Clock />}>
                        {lt(`keys.status.${status}` as const)}
                      </Badge>
                    )}
                    <code className="font-mono text-sm text-fg-subtle selectable">{key.prefix}…</code>
                  </div>
                  <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                    {lines.map((l) => (
                      <Badge
                        key={l.id}
                        size="sm"
                        tone={l.kind === "approval" && key.scopes.approval === "auto_approve" ? "pending" : l.kind === "exec" ? (key.scopes.allow_execute ? "primary" : "info") : "outline"}
                        icon={l.kind === "exec" ? key.scopes.allow_execute ? <ShieldAlert /> : <ShieldCheck /> : l.kind === "telegram" ? <Send /> : undefined}
                      >
                        {l.text}
                      </Badge>
                    ))}
                  </div>
                  <p className="mt-1.5 text-sm text-fg-subtle">
                    {key.last_used_at ? lt("keys.lastUsed", { when: formatRelative(key.last_used_at, now, language) }) : lt("keys.neverUsed")}
                    {" · "}
                    {lt("keys.created", { when: formatRelative(key.created_at, now, language) })}
                    {" · "}
                    {key.expires_at ? lt("keys.expires", { date: formatDate(key.expires_at, language) }) : lt("keys.noExpiry")}
                  </p>
                  {key.note ? <p className="mt-0.5 truncate text-sm text-fg-subtle italic">{key.note}</p> : null}
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  {status === "active" ? (
                    <Button variant="ghost" size="sm" icon={<Code2 />} onClick={() => onUseInSnippets(key)}>
                      {lt("keys.useInSnippets")}
                    </Button>
                  ) : null}
                  <DropdownMenu>
                    <DropdownMenuTrigger asChild>
                      <IconButton label={lt("keys.menu", { name: key.name })} icon={<Ellipsis />} variant="ghost" />
                    </DropdownMenuTrigger>
                    <DropdownMenuContent align="end">
                      {status === "active" ? (
                        <>
                          <DropdownMenuItem icon={<Ban />} onSelect={() => setToRevoke(key)}>
                            {lt("keys.revoke")}
                          </DropdownMenuItem>
                          <DropdownMenuSeparator />
                        </>
                      ) : null}
                      <DropdownMenuItem icon={<Trash2 />} destructive onSelect={() => setToDelete(key)}>
                        {lt("keys.delete")}
                      </DropdownMenuItem>
                    </DropdownMenuContent>
                  </DropdownMenu>
                </div>
              </li>
            );
          })}
        </ul>
      </Card>

      <ConfirmDialog
        open={!!toRevoke}
        onOpenChange={(open) => !open && setToRevoke(null)}
        title={lt("keys.revokeTitle", { name: toRevoke?.name ?? "" })}
        description={lt("keys.revokeBody")}
        confirmLabel={lt("keys.revokeConfirm")}
        onConfirm={async () => {
          if (toRevoke) await revoke.mutateAsync({ id: toRevoke.id });
          setToRevoke(null);
        }}
      />
      <ConfirmDialog
        open={!!toDelete}
        onOpenChange={(open) => !open && setToDelete(null)}
        title={lt("keys.deleteTitle", { name: toDelete?.name ?? "" })}
        description={toDelete && keyStatus(toDelete, now) === "active" ? lt("keys.deleteBodyActive") : lt("keys.deleteBody")}
        confirmLabel={lt("keys.deleteConfirm")}
        onConfirm={async () => {
          if (toDelete) await remove.mutateAsync({ id: toDelete.id });
          setToDelete(null);
        }}
      />
    </>
  );
}
