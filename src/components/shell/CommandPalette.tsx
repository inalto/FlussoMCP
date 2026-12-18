import { useEffect, useState, type ReactNode } from "react";
import { Command } from "cmdk";
import { ArrowUpCircle, CheckCheck, Keyboard, Languages, Monitor, Moon, Pause, Play, Plus, Send, Sun, Timer, TimerOff, UserPlus, Zap } from "lucide-react";
import { useT } from "@/i18n";
import { navigate } from "@/lib/router";
import { setUi, useUi } from "@/lib/ui-store";
import { useApproveNext, useAutoApprove, useServerPause, useThemeControl, useUpdater } from "@/lib/controls";
import { isInstalling, offeredVersion, paletteOpensDialog } from "@/lib/updates";
import { useActionCounts, useSettings, useTelegramStatus, useUpdateSettings } from "@/lib/api/hooks";
import { canLink, isConfigured } from "@/lib/telegram";
import { ConfirmDialog, KbdCombo } from "@/components/ui";
import { ALL_NAV_ITEMS } from "./nav";

export function CommandPalette() {
  const { t } = useT();
  const open = useUi("paletteOpen");
  const close = () => setUi({ paletteOpen: false });
  const { paused, setPaused } = useServerPause();
  const auto = useAutoApprove();
  const theme = useThemeControl();
  const approveNext = useApproveNext();
  const { data: counts } = useActionCounts();
  const { data: settings } = useSettings();
  const { data: telegram } = useTelegramStatus();
  const updateSettings = useUpdateSettings();
  const updater = useUpdater();
  const offered = paletteOpensDialog(updater.status) ? offeredVersion(updater.status) : null;
  // While an update installs the palette stays closed: its queue commands would race the
  // restart, and it must not cover the progress dialog that cannot be dismissed.
  const locked = isInstalling(updater.status);
  useEffect(() => {
    if (locked && open) setUi({ paletteOpen: false });
  }, [locked, open]);
  // "Forever" needs the same explicit confirmation as in the queue header.
  const [confirmForever, setConfirmForever] = useState(false);

  const run = (fn: () => void) => () => {
    close();
    fn();
  };

  return (
    <>
      <Command.Dialog
        open={open && !locked}
        onOpenChange={(v) => setUi({ paletteOpen: v })}
        label={t("palette.label")}
        loop
        overlayClassName="fixed inset-0 z-40 bg-overlay backdrop-blur-[1.5px] data-[state=open]:animate-fade-in"
        contentClassName="fixed top-[14vh] left-1/2 z-50 w-[min(600px,calc(100vw-32px))] -translate-x-1/2 overflow-hidden rounded-xl border border-border bg-surface shadow-lg data-[state=open]:animate-pop-in"
      >
        <Command.Input
          placeholder={t("palette.placeholder")}
          className="h-12 w-full border-b border-border bg-transparent px-4 text-md text-fg outline-none placeholder:text-fg-subtle"
        />
        <Command.List className="max-h-[min(420px,60vh)] overflow-y-auto p-1.5 [&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:pt-2 [&_[cmdk-group-heading]]:pb-1 [&_[cmdk-group-heading]]:text-2xs [&_[cmdk-group-heading]]:font-semibold [&_[cmdk-group-heading]]:tracking-wider [&_[cmdk-group-heading]]:text-fg-subtle [&_[cmdk-group-heading]]:uppercase">
          <Command.Empty className="py-8 text-center text-base text-fg-subtle">{t("palette.empty")}</Command.Empty>

          <Command.Group heading={t("palette.group.queue")}>
            <PaletteItem
              icon={<CheckCheck />}
              label={t("palette.approveNext")}
              hint={counts?.pending ? t("palette.pendingHint", { count: counts.pending }) : undefined}
              onSelect={run(() => void approveNext())}
              disabled={!counts?.pending}
            />
            <PaletteItem
              icon={paused ? <Play /> : <Pause />}
              label={paused ? t("server.resume") : t("server.pause")}
              onSelect={run(() => setPaused(!paused))}
            />
            {auto.until ? (
              <PaletteItem icon={<TimerOff />} label={t("auto.turnOff")} onSelect={run(() => auto.set("off"))} />
            ) : (
              <>
                <PaletteItem icon={<Timer />} label={t("palette.auto15")} keywords={["auto", "approva"]} onSelect={run(() => auto.set("15m"))} />
                <PaletteItem icon={<Timer />} label={t("palette.auto1h")} keywords={["auto", "approva"]} onSelect={run(() => auto.set("1h"))} />
                <PaletteItem icon={<Zap />} label={t("palette.autoForever")} keywords={["auto", "approva"]} onSelect={run(() => setConfirmForever(true))} />
              </>
            )}
          </Command.Group>

          <Command.Group heading={t("palette.group.navigate")}>
            {ALL_NAV_ITEMS.map((it) => {
              const Icon = it.icon;
              return (
                <PaletteItem
                  key={it.page}
                  icon={<Icon />}
                  label={t("palette.goTo", { page: t(it.label) })}
                  shortcut={`mod+${it.digit}`}
                  onSelect={run(() => navigate(it.page))}
                />
              );
            })}
            <PaletteItem icon={<Plus />} label={t("palette.newKey")} onSelect={run(() => navigate("keys", { new: "1" }))} />
            {telegram && !isConfigured(telegram) ? (
              <PaletteItem icon={<Send />} label={t("palette.telegramSetup")} keywords={["telegram", "bot", "telefono", "phone"]} onSelect={run(() => navigate("telegram", { setup: "1" }))} />
            ) : null}
            {canLink(telegram) ? (
              <PaletteItem icon={<UserPlus />} label={t("palette.telegramLink")} keywords={["telegram", "approvatore", "approver", "qr"]} onSelect={run(() => navigate("telegram", { link: "1" }))} />
            ) : null}
          </Command.Group>

          <Command.Group heading={t("palette.group.appearance")}>
            <PaletteItem icon={<Sun />} label={t("palette.themeLight")} onSelect={run(() => theme.setTheme("light"))} checked={theme.theme === "light"} />
            <PaletteItem icon={<Moon />} label={t("palette.themeDark")} onSelect={run(() => theme.setTheme("dark"))} checked={theme.theme === "dark"} />
            <PaletteItem icon={<Monitor />} label={t("palette.themeSystem")} onSelect={run(() => theme.setTheme("system"))} checked={theme.theme === "system"} />
            <PaletteItem
              icon={<Languages />}
              label={settings?.ui.language === "en" ? "Passa all'italiano" : "Switch to English"}
              keywords={["lingua", "language", "english", "italiano"]}
              onSelect={run(() => updateSettings.mutate({ patch: { ui_language: settings?.ui.language === "en" ? "it" : "en" } }))}
            />
          </Command.Group>

          <Command.Group heading={t("palette.group.help")}>
            <PaletteItem icon={<Keyboard />} label={t("shortcuts.title")} shortcut="?" onSelect={run(() => setUi({ shortcutsOpen: true }))} />
            <PaletteItem
              icon={<ArrowUpCircle />}
              label={t("update.check")}
              hint={offered ? t("update.paletteHint", { version: offered }) : undefined}
              keywords={["aggiornamento", "update", "versione", "version", "release"]}
              disabled={updater.checking}
              onSelect={run(() => (offered ? setUi({ updateOpen: true }) : void updater.check({ report: true })))}
            />
          </Command.Group>
        </Command.List>
        <div className="flex items-center gap-3 border-t border-border bg-surface-2 px-4 py-2 text-xs text-fg-subtle">
          <span className="flex items-center gap-1">
            <KbdCombo combo="↑" />
            <KbdCombo combo="↓" />
            {t("palette.footer.move")}
          </span>
          <span className="flex items-center gap-1">
            <KbdCombo combo="enter" />
            {t("palette.footer.run")}
          </span>
          <span className="flex items-center gap-1">
            <KbdCombo combo="escape" />
            {t("palette.footer.close")}
          </span>
        </div>
      </Command.Dialog>
      <ConfirmDialog
        open={confirmForever}
        onOpenChange={setConfirmForever}
        title={t("auto.foreverConfirmTitle")}
        description={t("auto.foreverConfirmBody")}
        confirmLabel={t("auto.foreverConfirm")}
        destructive
        onConfirm={() => auto.set("forever")}
      />
    </>
  );
}

function PaletteItem({
  icon,
  label,
  hint,
  shortcut,
  onSelect,
  disabled,
  checked,
  keywords,
}: {
  icon: ReactNode;
  label: string;
  hint?: string;
  shortcut?: string;
  onSelect: () => void;
  disabled?: boolean;
  checked?: boolean;
  keywords?: string[];
}) {
  return (
    <Command.Item
      value={label}
      keywords={keywords}
      onSelect={onSelect}
      disabled={disabled}
      className="flex h-9 cursor-default items-center gap-3 rounded-md px-2.5 text-base text-fg data-[disabled=true]:opacity-45 data-[selected=true]:bg-surface-hover [&_svg]:size-4 [&_svg]:text-fg-subtle"
    >
      {icon}
      <span className="flex-1 truncate">{label}</span>
      {checked ? <span className="size-1.5 rounded-full bg-primary" aria-hidden /> : null}
      {hint ? <span className="text-sm text-fg-subtle">{hint}</span> : null}
      {shortcut ? <KbdCombo combo={shortcut} /> : null}
    </Command.Item>
  );
}
