import { useState } from "react";
import { Ellipsis, Lock, Mail, Pencil, Plus, PlugZap, Send, SendHorizontal, Trash2 } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useHotkey, useNow } from "@/lib/hooks";
import { formatRelative } from "@/lib/format";
import { useApiMutation, useMailAccounts, useTags } from "@/lib/api/hooks";
import type { MailAccount } from "@/lib/api/types";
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
  PageHeader,
  Skeleton,
  StatusDot,
  Switch,
  TagList,
  toast,
} from "@/components/ui";
import { AccountDialog, ProviderGrid, ProviderMark } from "./AccountDialog";
import { mailMessages } from "./messages";
import { detectPreset, presetById, type PresetId } from "./presets";

type HealthTone = "success" | "danger" | "pending" | "neutral";

function healthOf(a: MailAccount, testing: boolean): { tone: HealthTone; key: "ok" | "fail" | "never" | "nopass" | "disabled" | "testing" } {
  if (testing) return { tone: "pending", key: "testing" };
  if (!a.enabled) return { tone: "neutral", key: "disabled" };
  if (!a.secret_ref) return { tone: "pending", key: "nopass" };
  if (a.last_check_ok === true) return { tone: "success", key: "ok" };
  if (a.last_check_ok === false) return { tone: "danger", key: "fail" };
  return { tone: "neutral", key: "never" };
}

export default function MailPage() {
  const { t, language } = useT();
  const lt = useLocalT(mailMessages);
  const query = useMailAccounts();
  const accounts = query.data ?? [];

  const [dialogOpen, setDialogOpen] = useState(false);
  const [editing, setEditing] = useState<MailAccount | null>(null);
  const [preset, setPreset] = useState<PresetId | null>(null);
  const [deleting, setDeleting] = useState<MailAccount | null>(null);
  const [testing, setTesting] = useState<Set<string>>(new Set());

  const testMutation = useApiMutation("mail_account_test");
  const enable = useApiMutation("mail_account_set_enabled");
  const remove = useApiMutation("mail_account_delete");

  const openNew = (p: PresetId | null = null) => {
    setEditing(null);
    setPreset(p);
    setDialogOpen(true);
  };
  const openEdit = (a: MailAccount) => {
    setEditing(a);
    setPreset(null);
    setDialogOpen(true);
  };

  useHotkey("n", () => openNew(), { enabled: !dialogOpen && !deleting });

  const runTest = async (a: MailAccount) => {
    setTesting((s) => new Set(s).add(a.id));
    try {
      const res = await testMutation.mutateAsync({ id: a.id });
      if (res.ok) toast.success(lt("testResultOk", { name: a.name }), { description: res.details.join(" · ") || res.message });
      else toast.error(lt("testResultFail", { name: a.name }), { description: res.message });
    } catch (e) {
      toast.error(lt("testResultFail", { name: a.name }), { description: errorMessage(e) });
    } finally {
      setTesting((s) => {
        const next = new Set(s);
        next.delete(a.id);
        return next;
      });
    }
  };

  const onSaved = (saved: MailAccount, info: { isNew: boolean; tested: boolean }) => {
    if (!info.isNew) {
      toast.success(lt("save.updated", { name: saved.name }));
      return;
    }
    if (info.tested) {
      toast.success(lt("save.addedTitle", { name: saved.name }));
      return;
    }
    toast.success(lt("save.addedTitle", { name: saved.name }), {
      description: lt("save.addedBody"),
      action: { label: lt("save.testNow"), onClick: () => void runTest(saved) },
    });
  };

  const toggle = (a: MailAccount, enabled: boolean) =>
    enable.mutate(
      { id: a.id, enabled },
      {
        onSuccess: () => toast.info(enabled ? lt("enabledOn", { name: a.name }) : lt("enabledOff", { name: a.name })),
        onError: (e) => toast.error(lt("toggleFailed"), { description: errorMessage(e) }),
      },
    );

  const addButton = (
    <Button variant="primary" icon={<Plus />} shortcut="N" onClick={() => openNew()}>
      {lt("add")}
    </Button>
  );

  return (
    <div className="flex h-full flex-col">
      <PageHeader
        title={t("nav.mail")}
        description={lt("subtitle")}
        actions={accounts.length > 0 ? addButton : undefined}
      />
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex max-w-4xl flex-col gap-3 px-6 py-5">
          {query.isLoading ? (
            <>
              <AccountSkeleton />
              <AccountSkeleton />
            </>
          ) : query.isError ? (
            <ErrorState error={query.error} onRetry={() => void query.refetch()} />
          ) : accounts.length === 0 ? (
            <EmptyAccounts onPick={(p) => openNew(p)} />
          ) : (
            accounts.map((a) => (
              <AccountRow
                key={a.id}
                account={a}
                language={language}
                testing={testing.has(a.id)}
                onEdit={() => openEdit(a)}
                onTest={() => void runTest(a)}
                onDelete={() => setDeleting(a)}
                onToggle={(v) => toggle(a, v)}
              />
            ))
          )}
        </div>
      </div>

      <AccountDialog open={dialogOpen} onOpenChange={setDialogOpen} account={editing} initialPreset={preset} onSaved={onSaved} />

      <ConfirmDialog
        open={!!deleting}
        onOpenChange={(o) => !o && setDeleting(null)}
        title={lt("delete.title", { name: deleting?.name ?? "" })}
        description={lt("delete.body")}
        confirmLabel={lt("delete.confirm")}
        onConfirm={async () => {
          if (!deleting) return;
          try {
            await remove.mutateAsync({ id: deleting.id });
            toast.success(lt("delete.done", { name: deleting.name }));
          } catch (e) {
            toast.error(t("common.deleteError"), { description: errorMessage(e) });
            throw e;
          }
        }}
      />
    </div>
  );
}

function EmptyAccounts({ onPick }: { onPick: (p: PresetId) => void }) {
  const lt = useLocalT(mailMessages);
  return (
    <div className="flex flex-col items-center">
      <EmptyState icon={<Mail />} title={lt("emptyTitle")} description={lt("emptyBody")} />
      <div className="w-full max-w-2xl">
        <ProviderGrid onPick={onPick} />
        <p className="mt-4 flex items-center justify-center gap-1.5 text-center text-sm text-fg-subtle">
          <Lock className="size-3.5" />
          {lt("emptyHint")}
        </p>
      </div>
    </div>
  );
}

function AccountSkeleton() {
  return (
    <Card className="flex items-center gap-4 p-4">
      <Skeleton className="size-10 rounded-lg" />
      <div className="flex flex-1 flex-col gap-2">
        <Skeleton className="h-4 w-40" />
        <Skeleton className="h-3 w-64" />
      </div>
      <Skeleton className="h-5 w-9 rounded-full" />
    </Card>
  );
}

interface AccountRowProps {
  account: MailAccount;
  language: "it" | "en";
  testing: boolean;
  onEdit: () => void;
  onTest: () => void;
  onDelete: () => void;
  onToggle: (enabled: boolean) => void;
}

function AccountRow({ account: a, language, testing, onEdit, onTest, onDelete, onToggle }: AccountRowProps) {
  const { t } = useT();
  const lt = useLocalT(mailMessages);
  const now = useNow(30_000);
  const { data: tags } = useTags();
  const health = healthOf(a, testing);
  const when = formatRelative(a.last_check_at, now, language);
  const preset = presetById(detectPreset(a.imap_host));

  const healthText =
    health.key === "ok"
      ? lt("health.ok", { when })
      : health.key === "fail"
        ? lt("health.fail", { when })
        : health.key === "never"
          ? lt("health.never")
          : health.key === "nopass"
            ? lt("health.nopass")
            : health.key === "testing"
              ? lt("health.testing")
              : lt("health.disabled");

  return (
    <Card className={cn("group flex flex-col gap-3 p-4 transition-colors hover:border-border-strong", !a.enabled && "bg-surface-2")}>
      <div className="flex items-start gap-3.5">
        <div className={cn(!a.enabled && "opacity-60")}>
          <ProviderMark preset={preset} size="lg" />
        </div>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <button
              type="button"
              onClick={onEdit}
              className="truncate rounded font-display text-md font-bold text-fg hover:text-primary"
            >
              {a.name}
            </button>
            {a.can_send ? (
              <Badge size="sm" tone="neutral" icon={<SendHorizontal />}>
                {lt("canSend")}
              </Badge>
            ) : (
              <Badge size="sm" tone="outline" title={lt("readonlyHint")}>
                {lt("readonly")}
              </Badge>
            )}
          </div>
          <p className="selectable truncate text-base text-fg-muted">{a.display_name ? `${a.display_name} · ${a.email}` : a.email}</p>
          <p className="mt-1.5 flex items-center gap-2 text-sm" role="status">
            <StatusDot tone={health.tone} pulse={testing} />
            <span className={cn(health.tone === "danger" ? "text-danger-fg" : health.tone === "pending" ? "text-pending-fg" : "text-fg-subtle")}>{healthText}</span>
          </p>
          {health.key === "fail" && a.last_check_error ? (
            <p className="selectable mt-1 rounded-md bg-danger-soft px-2.5 py-1.5 font-mono text-xs break-words text-danger-fg">{a.last_check_error}</p>
          ) : null}
        </div>
        <div className="flex shrink-0 items-center gap-1.5">
          <Switch size="sm" checked={a.enabled} onCheckedChange={onToggle} aria-label={lt("enabledToggle", { name: a.name })} />
          <IconButton label={lt("test")} icon={<PlugZap />} size="sm" onClick={onTest} disabled={testing || !a.enabled} />
          <IconButton label={lt("edit")} icon={<Pencil />} size="sm" onClick={onEdit} />
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <IconButton label={lt("actions", { name: a.name })} icon={<Ellipsis />} size="sm" noTooltip />
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem icon={<Pencil />} onSelect={onEdit}>
                {t("common.edit")}
              </DropdownMenuItem>
              <DropdownMenuItem icon={<PlugZap />} onSelect={onTest}>
                {lt("test")}
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem icon={<Trash2 />} destructive onSelect={onDelete}>
                {lt("delete")}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 border-t border-border pt-3">
        <span className="inline-flex items-center gap-1.5 font-mono text-xs text-fg-subtle">
          <Mail className="size-3" />
          {lt("imapLine", { host: a.imap_host, port: a.imap_port })}
        </span>
        <span className="inline-flex items-center gap-1.5 font-mono text-xs text-fg-subtle">
          <Send className="size-3" />
          {lt("smtpLine", { host: a.smtp_host, port: a.smtp_port })}
        </span>
        <div className="ml-auto">
          <TagList ids={a.tag_ids} tags={tags} max={4} />
        </div>
      </div>
    </Card>
  );
}
