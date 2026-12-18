import { AlertCircle, ArrowUpCircle, CircleCheck, RefreshCw } from "lucide-react";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useAppInfo, useSettings, useUpdateSettings } from "@/lib/api/hooks";
import type { UpdateStatus } from "@/lib/api/types";
import { useUpdater } from "@/lib/controls";
import { formatRelative } from "@/lib/format";
import { useNow } from "@/lib/hooks";
import { setUi } from "@/lib/ui-store";
import { isInstalling, offeredVersion, showsAffordance } from "@/lib/updates";
import { Button, Spinner, Switch, toast } from "@/components/ui";
import { settingsMessages } from "./messages";
import { SettingRow, SettingsSection } from "./parts";

/** "Aggiornamenti": installed version, last check, manual check, automatic check switch. */
export function UpdatesSection() {
  const { t } = useT();
  const lt = useLocalT(settingsMessages);
  const settings = useSettings().data;
  const update = useUpdateSettings();
  const info = useAppInfo().data;
  const { status, check, checking } = useUpdater();
  const autoCheck = settings?.updates.auto_check ?? true;
  const skipped = settings?.updates.skipped_version ?? null;
  const offered = showsAffordance(status) ? offeredVersion(status) : null;

  return (
    <SettingsSection id="updates" title={lt("secUpdates")} description={lt("secUpdatesDesc")}>
      <SettingRow title={t("update.version")} description={<LastCheck status={status} checking={checking} />}>
        <div className="flex items-center gap-2">
          <span className="font-display text-md font-bold text-fg tabular">{info?.version ?? "—"}</span>
          {offered ? (
            <Button size="sm" variant="primary" icon={<ArrowUpCircle />} onClick={() => setUi({ updateOpen: true })}>
              {t("update.availableShort", { version: offered })}
            </Button>
          ) : null}
          {/* Also after a failed install: a newer release may fix it. */}
          {!offered || status?.state === "error" ? (
            <Button size="sm" variant="secondary" icon={<RefreshCw />} loading={checking} disabled={isInstalling(status)} onClick={() => void check()}>
              {t("update.checkNow")}
            </Button>
          ) : null}
        </div>
      </SettingRow>
      <SettingRow title={t("update.autoCheck")} description={t("update.autoCheckDesc")} htmlFor="set-update-auto">
        <Switch
          id="set-update-auto"
          aria-label={t("update.autoCheck")}
          checked={autoCheck}
          disabled={!settings}
          onCheckedChange={(v) =>
            update.mutate({ patch: { updates_auto_check: v } }, { onError: (e) => toast.error(lt("saveFailed"), { description: errorMessage(e) }) })
          }
        />
      </SettingRow>
      {skipped ? <p className="px-4 py-3 text-sm text-fg-subtle">{t("update.skippedVersion", { version: skipped })}</p> : null}
    </SettingsSection>
  );
}

function LastCheck({ status, checking }: { status: UpdateStatus | undefined; checking: boolean }) {
  const { t, language } = useT();
  const now = useNow(30_000);
  if (checking) {
    return (
      <span className="flex items-center gap-1.5">
        <Spinner className="size-3" />
        {t("update.checking")}
      </span>
    );
  }
  let text = t("update.lastCheckNever");
  let icon = null;
  switch (status?.state) {
    case "up_to_date":
      // The check may be newer than the last tick of the clock: never show it in the future.
      text = t("update.lastCheckUpToDate", { when: formatRelative(status.checked_at, Math.max(now, Date.parse(status.checked_at)), language) });
      icon = <CircleCheck className="size-3.5 shrink-0 text-success" />;
      break;
    case "available":
    case "unsupported":
      text = t("update.lastCheckAvailable", { version: status.version });
      icon = <ArrowUpCircle className="size-3.5 shrink-0 text-primary" />;
      break;
    case "downloading":
    case "ready":
    case "installing":
      text = t("update.lastCheckInstalling", { version: status.version });
      icon = <Spinner className="size-3" />;
      break;
    case "error":
      // `version` set = the check worked, the installation of that release failed.
      text = status.version ? t("update.lastInstallError", { version: status.version, message: status.message }) : t("update.lastCheckError", { message: status.message });
      icon = <AlertCircle className="size-3.5 shrink-0 text-danger" />;
      break;
  }
  return (
    <span className="flex items-start gap-1.5">
      {icon ? <span className="mt-px flex">{icon}</span> : null}
      <span>
        {t("update.lastCheck")}: {text}
      </span>
    </span>
  );
}
