import { useState } from "react";
import { ArrowRight, Bell, BellOff } from "lucide-react";
import { useLocalT } from "@/i18n";
import { errorMessage, isTauri } from "@/lib/api";
import { useSettings, useTelegramStatus, useUpdateSettings } from "@/lib/api/hooks";
import { navigate } from "@/lib/router";
import { isConfigured } from "@/lib/telegram";
import { telegramMessages } from "@/pages/telegram/messages";
import type { Language, SettingsPatch, Theme } from "@/lib/api/types";
import { Button, SegmentedControl, Switch, toast } from "@/components/ui";
import { settingsMessages } from "./messages";
import { NumberSetting, SettingRow, SettingsSection } from "./parts";

/** Saves a patch and reports a failure; used by every instant setting. */
function useSave() {
  const lt = useLocalT(settingsMessages);
  const update = useUpdateSettings();
  return (patch: SettingsPatch) => update.mutateAsync({ patch }).catch((e) => {
    toast.error(lt("saveFailed"), { description: errorMessage(e) });
    throw e;
  });
}

export function ApprovalSection() {
  const lt = useLocalT(settingsMessages);
  const settings = useSettings().data;
  const save = useSave();
  const hours = settings?.approval.expire_hours ?? 24;
  const human = hours >= 48 ? lt("expireHuman_days_other", { n: Math.round(hours / 24) }) : hours === 24 ? lt("expireHuman_days_one", { n: 1 }) : lt("expireHuman_hours", { n: hours });
  return (
    <SettingsSection id="approval" title={lt("secApproval")} description={lt("secApprovalDesc")}>
      <NumberSetting
        title={lt("waitSeconds")}
        description={lt("waitSecondsDesc")}
        hint={lt("waitHint")}
        value={settings?.approval.wait_seconds}
        min={0}
        max={45}
        unit={lt("waitUnit")}
        onCommit={(v) => save({ approval_wait_seconds: v })}
      />
      <NumberSetting
        title={lt("expireHours")}
        description={lt("expireHoursDesc")}
        hint={lt("expireHint", { human })}
        value={settings?.approval.expire_hours}
        min={1}
        max={720}
        unit={lt("expireUnit")}
        onCommit={(v) => save({ approval_expire_hours: v })}
      />
    </SettingsSection>
  );
}

export function AppearanceSection() {
  const lt = useLocalT(settingsMessages);
  const settings = useSettings().data;
  const save = useSave();
  return (
    <SettingsSection id="appearance" title={lt("secAppearance")} description={lt("secAppearanceDesc")}>
      <SettingRow title={lt("theme")} description={lt("themeDesc")}>
        <SegmentedControl<Theme>
          aria-label={lt("theme")}
          value={settings?.ui.theme ?? "system"}
          onValueChange={(v) => void save({ ui_theme: v }).catch(() => undefined)}
          options={[
            { value: "system", label: lt("themeSystem") },
            { value: "light", label: lt("themeLight") },
            { value: "dark", label: lt("themeDark") },
          ]}
        />
      </SettingRow>
      <SettingRow title={lt("language")} description={lt("languageDesc")}>
        <SegmentedControl<Language>
          aria-label={lt("language")}
          value={settings?.ui.language ?? "it"}
          onValueChange={(v) => void save({ ui_language: v }).catch(() => undefined)}
          options={[
            { value: "it", label: "Italiano" },
            { value: "en", label: "English" },
          ]}
        />
      </SettingRow>
    </SettingsSection>
  );
}

export function NotificationsSection() {
  const lt = useLocalT(settingsMessages);
  const settings = useSettings().data;
  const save = useSave();
  const [testing, setTesting] = useState(false);

  const sendTest = async () => {
    setTesting(true);
    try {
      if (isTauri) {
        const n = await import("@tauri-apps/plugin-notification");
        let granted = await n.isPermissionGranted();
        if (!granted) granted = (await n.requestPermission()) === "granted";
        if (!granted) {
          toast.error(lt("notifyDenied"), { description: lt("notifyDeniedBody") });
          return;
        }
        n.sendNotification({ title: lt("notifyTestTitle"), body: lt("notifyTestBody") });
      } else if ("Notification" in window) {
        const permission = Notification.permission === "default" ? await Notification.requestPermission() : Notification.permission;
        if (permission !== "granted") {
          toast.error(lt("notifyDenied"), { description: lt("notifyDeniedBody") });
          return;
        }
        new Notification(lt("notifyTestTitle"), { body: lt("notifyTestBody") });
      } else {
        toast.info(lt("notifyTestTitle"), { description: lt("notifyTestBody") });
      }
    } catch (e) {
      toast.error(lt("notifyDenied"), { description: errorMessage(e) });
    } finally {
      setTesting(false);
    }
  };

  const enabled = settings?.notifications.enabled ?? true;
  const telegram = useTelegramStatus().data;
  const tgt = useLocalT(telegramMessages);
  return (
    <SettingsSection id="notifications" title={lt("secNotifications")} description={lt("secNotificationsDesc")}>
      <SettingRow title={lt("notifications")} description={lt("notificationsDesc")} htmlFor="set-notify">
        <div className="flex items-center gap-3">
          <Button size="sm" variant="secondary" icon={enabled ? <Bell /> : <BellOff />} loading={testing} onClick={() => void sendTest()}>
            {lt("notifyTest")}
          </Button>
          <Switch id="set-notify" aria-label={lt("notifications")} checked={enabled} disabled={!settings} onCheckedChange={(v) => void save({ notifications_enabled: v }).catch(() => undefined)} />
        </div>
      </SettingRow>
      <SettingRow
        title={lt("telegramRow")}
        description={telegram && isConfigured(telegram) && telegram.bot ? lt("telegramRowOn", { username: telegram.bot.username, state: tgt(`state.${telegram.connection.state}`) }) : lt("telegramRowOff")}
      >
        <Button size="sm" variant="secondary" iconRight={<ArrowRight />} onClick={() => navigate("telegram", telegram && isConfigured(telegram) ? undefined : { setup: "1" })}>
          {telegram && isConfigured(telegram) ? lt("telegramRowOpen") : lt("telegramRowSetup")}
        </Button>
      </SettingRow>
    </SettingsSection>
  );
}

export function BehaviorSection() {
  const lt = useLocalT(settingsMessages);
  const settings = useSettings().data;
  const save = useSave();
  return (
    <SettingsSection id="behavior" title={lt("secBehavior")} description={lt("secBehaviorDesc")}>
      <SettingRow title={lt("closeToTray")} description={lt("closeToTrayDesc")} htmlFor="set-tray">
        <Switch id="set-tray" aria-label={lt("closeToTray")} checked={settings?.app.close_to_tray ?? true} disabled={!settings} onCheckedChange={(v) => void save({ app_close_to_tray: v }).catch(() => undefined)} />
      </SettingRow>
    </SettingsSection>
  );
}
