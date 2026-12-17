import { useState } from "react";
import { Globe, RotateCw, ShieldAlert } from "lucide-react";
import { useLocalT, useT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation, useServerInfo, useSettings, useUpdateSettings } from "@/lib/api/hooks";
import { Badge, Button, ConfirmDialog, CopyButton, StatusDot, Switch, toast } from "@/components/ui";
import { settingsMessages } from "./messages";
import { NumberSetting, SettingRow, SettingsSection } from "./parts";

export function ServerSection() {
  const lt = useLocalT(settingsMessages);
  const settings = useSettings().data;
  const info = useServerInfo().data;
  const update = useUpdateSettings();
  const restart = useApiMutation("server_restart", {
    onSuccess: (status) => {
      if (status.state === "error") toast.error(lt("restartFailed"), { description: status.error ?? undefined });
      else toast.success(lt("restartedTitle"), { description: lt("restartedBody", { url: status.url }) });
    },
    onError: (e) => toast.error(lt("restartFailed"), { description: errorMessage(e) }),
  });
  const [confirmLan, setConfirmLan] = useState(false);

  const status = info?.status;
  // The running server is the source of truth: a restart is needed when it differs from the saved setting.
  const needsRestart =
    !!settings &&
    !!status &&
    status.state !== "starting" &&
    (status.port !== settings.server.port || (status.host === "0.0.0.0") !== settings.server.bind_lan);

  const setLan = (value: boolean) =>
    update.mutateAsync({ patch: { server_bind_lan: value } }).catch((e) => {
      toast.error(lt("saveFailed"), { description: errorMessage(e) });
      throw e;
    });

  return (
    <SettingsSection id="server" title={lt("secServer")} description={lt("secServerDesc")}>
      <SettingRow title={lt("serverState")}>
        <ServerState />
      </SettingRow>
      {info ? (
        <SettingRow title={lt("serverUrl")} stacked>
          <div className="flex items-center gap-1 rounded-md border border-border bg-surface-2 py-1 pr-1 pl-3">
            <code className="min-w-0 flex-1 truncate font-mono text-sm text-fg selectable">{info.mcp_url}</code>
            <CopyButton value={info.mcp_url} size="sm" />
          </div>
        </SettingRow>
      ) : null}
      <NumberSetting
        title={lt("port")}
        hint={lt("portHint")}
        value={settings?.server.port}
        min={1024}
        max={65535}
        unit=""
        onCommit={(v) => update.mutateAsync({ patch: { server_port: v } })}
      />
      <SettingRow title={lt("lan")} description={lt("lanDesc")} htmlFor="set-lan">
        <Switch
          id="set-lan"
          aria-label={lt("lan")}
          checked={settings?.server.bind_lan ?? false}
          disabled={!settings}
          onCheckedChange={(on) => {
            if (on) setConfirmLan(true);
            else void setLan(false).catch(() => undefined);
          }}
        />
      </SettingRow>
      {settings?.server.bind_lan ? (
        <div className="bg-pending-soft px-4 py-3.5" role="note">
          <div className="flex gap-3">
            <ShieldAlert className="mt-0.5 size-5 shrink-0 text-pending-fg" />
            <div className="min-w-0 flex-1 text-sm text-pending-fg">
              <p className="font-semibold">{lt("lanActiveTitle")}</p>
              <p className="mt-0.5">{lt("lanActiveBody")}</p>
              {info && info.lan_urls.length > 0 ? (
                <div className="mt-2">
                  <p className="text-xs font-semibold tracking-wide uppercase opacity-80">{lt("lanUrls")}</p>
                  <ul className="mt-1 flex flex-col gap-1">
                    {info.lan_urls.map((u) => (
                      <li key={u} className="flex items-center gap-1">
                        <code className="font-mono text-sm selectable">{u}</code>
                        <CopyButton value={u} size="xs" />
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </div>
          </div>
        </div>
      ) : null}
      {needsRestart || restart.isPending ? (
        <div className="flex flex-wrap items-center gap-3 bg-info-soft px-4 py-3" role="status">
          <RotateCw className={restart.isPending ? "size-4 animate-spin-slow text-info-fg" : "size-4 text-info-fg"} />
          <p className="min-w-0 flex-1 text-sm text-info-fg">{restart.isPending ? lt("restarting") : lt("restartNeeded")}</p>
          <Button size="sm" variant="primary" loading={restart.isPending} onClick={() => restart.mutate({})}>
            {lt("restartNow")}
          </Button>
        </div>
      ) : null}

      <ConfirmDialog
        open={confirmLan}
        onOpenChange={setConfirmLan}
        title={lt("lanWarnTitle")}
        description={lt("lanWarnBody")}
        confirmLabel={lt("lanWarnConfirm")}
        onConfirm={() => setLan(true)}
      />
    </SettingsSection>
  );
}

function ServerState() {
  const lt = useLocalT(settingsMessages);
  const { t } = useT();
  const status = useServerInfo().data?.status;
  if (!status) return <span className="text-sm text-fg-subtle">{t("common.loading")}</span>;
  if (status.paused && status.state === "running") {
    return (
      <Badge tone="pending" icon={<StatusDot tone="pending" />}>
        {lt("serverPaused")}
      </Badge>
    );
  }
  const map = {
    running: { tone: "success", label: lt("serverRunning") },
    starting: { tone: "info", label: lt("serverStarting") },
    stopped: { tone: "neutral", label: lt("serverStopped") },
    error: { tone: "danger", label: lt("serverError") },
  } as const;
  const m = map[status.state];
  return (
    <span className="flex items-center gap-2 text-base text-fg">
      <Globe className="size-4 text-fg-subtle" />
      <Badge tone={m.tone} dot>
        {m.label}
      </Badge>
      {status.state === "error" && status.error ? <span className="max-w-[240px] truncate text-sm text-danger-fg">{status.error}</span> : null}
    </span>
  );
}
