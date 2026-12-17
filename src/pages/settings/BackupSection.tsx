import { useState } from "react";
import { DatabaseBackup, FolderOpen, History, Undo2 } from "lucide-react";
import { useLocalT, useT } from "@/i18n";
import { errorMessage, invoke } from "@/lib/api";
import { formatBytes, formatDateTime, formatRelative } from "@/lib/format";
import { useNow } from "@/lib/hooks";
import { useApiMutation, useAppInfo, useBackups, useSettings, useUpdateSettings } from "@/lib/api/hooks";
import type { BackupInfo } from "@/lib/api/types";
import { Badge, Button, ConfirmDialog, EmptyState, ErrorState, Skeleton, Switch, Tooltip, toast } from "@/components/ui";
import { settingsMessages } from "./messages";
import { NumberSetting, SettingRow, SettingsSection } from "./parts";

export function BackupSection() {
  const lt = useLocalT(settingsMessages);
  const { language } = useT();
  const settings = useSettings().data;
  const update = useUpdateSettings();
  const backups = useBackups();
  const appInfo = useAppInfo();
  const [restoreFor, setRestoreFor] = useState<BackupInfo | null>(null);

  const backupNow = useApiMutation("backup_now", {
    onSuccess: (b) => toast.success(lt("backupCreated"), { description: lt("backupCreatedBody", { name: b.file_name, size: formatBytes(b.size_bytes, language) }) }),
    onError: (e) => toast.error(lt("backupFailed"), { description: errorMessage(e) }),
  });
  const restore = useApiMutation("backup_restore");
  const cancelRestore = useApiMutation("backup_restore_cancel", {
    onSuccess: () => toast.info(lt("restoreCancelled")),
    onError: (e) => toast.error(lt("saveFailed"), { description: errorMessage(e) }),
  });
  const relaunch = useApiMutation("app_restart", { onError: (e) => toast.error(lt("restartFailedApp"), { description: errorMessage(e) }) });

  const pending = appInfo.data?.pending_restore ?? null;

  const openFolder = () =>
    invoke("open_data_dir").catch((e) => toast.error(lt("openFolderFailed"), { description: errorMessage(e) }));

  return (
    <SettingsSection id="backup" title={lt("secBackup")} description={lt("secBackupDesc")}>
      {pending ? (
        <div role="status" className="flex flex-wrap items-center gap-3 bg-pending-soft px-4 py-3.5">
          <Undo2 className="size-5 shrink-0 text-pending-fg" />
          <div className="min-w-0 flex-1 text-sm text-pending-fg">
            <p className="font-semibold">{lt("pendingRestoreTitle")}</p>
            <p className="mt-0.5">{lt("pendingRestoreBody", { name: pending })}</p>
          </div>
          <div className="flex gap-2">
            <Button size="sm" variant="secondary" loading={cancelRestore.isPending} onClick={() => cancelRestore.mutate({})}>
              {lt("cancelRestore")}
            </Button>
            <Button size="sm" variant="pending" loading={relaunch.isPending} onClick={() => relaunch.mutate({})}>
              {lt("restartApp")}
            </Button>
          </div>
        </div>
      ) : null}

      <SettingRow title={lt("backupAuto")} description={lt("backupAutoDesc")} htmlFor="set-backup-auto">
        <Switch
          id="set-backup-auto"
          aria-label={lt("backupAuto")}
          checked={settings?.backup.auto ?? true}
          disabled={!settings}
          onCheckedChange={(v) =>
            update.mutate({ patch: { backup_auto: v } }, { onError: (e) => toast.error(lt("saveFailed"), { description: errorMessage(e) }) })
          }
        />
      </SettingRow>
      <NumberSetting
        title={lt("backupKeep")}
        description={lt("backupKeepDesc")}
        hint={lt("backupKeepHint")}
        value={settings?.backup.keep}
        min={1}
        max={365}
        unit={lt("backupKeepUnit")}
        onCommit={(v) => update.mutateAsync({ patch: { backup_keep: v } })}
      />

      <div className="px-4 py-3.5">
        <div className="mb-3 flex flex-wrap items-center gap-2">
          <h3 className="mr-auto text-base font-medium text-fg">{lt("backupList")}</h3>
          <Button size="sm" variant="ghost" icon={<FolderOpen />} onClick={() => void openFolder()}>
            {lt("backupFolder")}
          </Button>
          <Button size="sm" variant="primary" icon={<DatabaseBackup />} loading={backupNow.isPending} onClick={() => backupNow.mutate({})}>
            {backupNow.isPending ? lt("backupCreating") : lt("backupNow")}
          </Button>
        </div>
        {backups.isLoading ? (
          <div className="flex flex-col gap-2" aria-hidden>
            <Skeleton className="h-11" />
            <Skeleton className="h-11" />
          </div>
        ) : backups.isError ? (
          <ErrorState error={backups.error} onRetry={() => void backups.refetch()} />
        ) : (backups.data ?? []).length === 0 ? (
          <EmptyState
            size="sm"
            icon={<History />}
            title={lt("backupEmptyTitle")}
            description={lt("backupEmptyBody")}
            actions={
              <Button variant="primary" icon={<DatabaseBackup />} loading={backupNow.isPending} onClick={() => backupNow.mutate({})}>
                {lt("backupNow")}
              </Button>
            }
          />
        ) : (
          <ul className="divide-y divide-border overflow-hidden rounded-lg border border-border">
            {(backups.data ?? []).map((b) => (
              <BackupRow key={b.file_name} backup={b} onRestore={() => setRestoreFor(b)} disabled={pending !== null} />
            ))}
          </ul>
        )}
      </div>

      <ConfirmDialog
        open={restoreFor !== null}
        onOpenChange={(open) => !open && setRestoreFor(null)}
        title={lt("restoreTitle")}
        description={restoreFor ? lt("restoreBody", { date: formatDateTime(restoreFor.created_at, language) }) : undefined}
        confirmLabel={lt("restoreConfirm")}
        onConfirm={async () => {
          if (!restoreFor) return;
          try {
            await restore.mutateAsync({ file_name: restoreFor.file_name });
            toast.success(lt("restoreScheduledTitle"), {
              description: lt("restoreScheduledBody"),
              action: { label: lt("restartApp"), onClick: () => relaunch.mutate({}) },
            });
          } catch (e) {
            toast.error(lt("restoreFailed"), { description: errorMessage(e) });
            throw e;
          }
        }}
      >
        <p className="text-sm text-fg-subtle">{lt("restoreBody2")}</p>
        {restoreFor ? <p className="mt-2 truncate font-mono text-xs text-fg-muted">{restoreFor.file_name}</p> : null}
      </ConfirmDialog>
    </SettingsSection>
  );
}

function BackupRow({ backup, onRestore, disabled }: { backup: BackupInfo; onRestore: () => void; disabled: boolean }) {
  const lt = useLocalT(settingsMessages);
  const { language } = useT();
  const now = useNow(60_000);
  return (
    <li className="flex items-center gap-3 px-3 py-2.5">
      <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-neutral-soft text-neutral-fg">
        <DatabaseBackup className="size-4" />
      </span>
      <div className="min-w-0 flex-1">
        <p className="flex items-center gap-2 text-base text-fg">
          <span title={formatDateTime(backup.created_at, language)}>{formatRelative(backup.created_at, now, language)}</span>
          {backup.safety_copy ? (
            <Tooltip content={lt("backupSafetyHint")}>
              <Badge tone="info" size="sm">
                {lt("backupSafety")}
              </Badge>
            </Tooltip>
          ) : null}
        </p>
        <p className="truncate font-mono text-xs text-fg-subtle" title={backup.file_name}>
          {backup.file_name}
        </p>
      </div>
      <span className="shrink-0 text-sm text-fg-subtle tabular">{formatBytes(backup.size_bytes, language)}</span>
      <Button size="sm" variant="secondary" icon={<Undo2 />} disabled={disabled} onClick={onRestore}>
        {lt("backupRestore")}
      </Button>
    </li>
  );
}
