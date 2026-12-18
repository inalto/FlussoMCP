/**
 * App-wide actions shared by the sidebar, the command palette and the queue page, so the
 * same control always behaves (and reports) the same way.
 */
import { useCallback } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { invoke, errorMessage } from "@/lib/api";
import { qk, useApiMutation, useServerStatus, useSetAutoApprove, useSetServerPaused, useSettings, useUpdateSettings, useUpdateStatus } from "@/lib/api/hooks";
import type { AutoApproveDuration, Theme } from "@/lib/api/types";
import { toast } from "@/components/ui/toast";
import { useT } from "@/i18n";
import { nextTheme, storedTheme } from "@/lib/theme";
import { setUi } from "@/lib/ui-store";

export function useServerPause() {
  const { t } = useT();
  const status = useServerStatus();
  const settings = useSettings();
  const mutation = useSetServerPaused();
  const paused = status.data?.paused ?? settings.data?.server.paused ?? false;

  const setPaused = useCallback(
    (value: boolean, opts?: { silent?: boolean }) => {
      mutation.mutate(
        { paused: value },
        {
          onSuccess: () => {
            if (opts?.silent) return;
            toast({
              id: "server-pause",
              tone: value ? "warning" : "success",
              title: value ? t("server.pausedToast") : t("server.resumedToast"),
              description: value ? t("server.pausedToastHint") : undefined,
              action: { label: t("common.undo"), onClick: () => setPaused(!value, { silent: true }) },
            });
          },
          onError: (e) => toast.error(t("server.pauseFailed"), { description: errorMessage(e) }),
        },
      );
    },
    [mutation, t],
  );

  return { paused, setPaused, toggle: () => setPaused(!paused), pending: mutation.isPending };
}

export function useAutoApprove() {
  const { t } = useT();
  const settings = useSettings();
  const mutation = useSetAutoApprove();
  const until = settings.data?.approval.auto_all_until ?? null;

  const set = useCallback(
    (duration: AutoApproveDuration, opts?: { silent?: boolean }) => {
      const previous = until;
      mutation.mutate(
        { duration },
        {
          onSuccess: () => {
            if (opts?.silent) return;
            if (duration === "off") {
              toast({ id: "auto-approve", tone: "success", title: t("auto.offToast") });
            } else {
              toast({
                id: "auto-approve",
                tone: "warning",
                title: t("auto.onToast"),
                description: t(`auto.onToast.${duration}`),
                action: previous === null ? { label: t("common.undo"), onClick: () => set("off", { silent: true }) } : undefined,
              });
            }
          },
          onError: (e) => toast.error(t("auto.failed"), { description: errorMessage(e) }),
        },
      );
    },
    [mutation, t, until],
  );

  return { until, set, pending: mutation.isPending };
}

export function useThemeControl() {
  const settings = useSettings();
  const update = useUpdateSettings();
  const theme: Theme = settings.data?.ui.theme ?? storedTheme();
  const setTheme = useCallback((value: Theme) => update.mutate({ patch: { ui_theme: value } }), [update]);
  return { theme, setTheme, cycle: () => setTheme(nextTheme(theme)) };
}

/** Approve the oldest pending action (command palette). */
export function useApproveNext() {
  const { t } = useT();
  const client = useQueryClient();
  return useCallback(async () => {
    try {
      const page = await invoke("actions_list", { filter: { statuses: ["pending"], oldest_first: true, limit: 1 } });
      const next = page.items[0];
      if (!next) {
        toast.info(t("queue.nothingToApprove"));
        return;
      }
      toast({ id: `approve-${next.id}`, title: t("queue.approving"), description: next.summary });
      const result = await invoke("action_approve", { id: next.id });
      void client.invalidateQueries({ queryKey: qk.actions });
      if (result.status === "failed") {
        toast.error(t("queue.toast.failed"), { id: `approve-${next.id}`, description: result.error ?? result.summary });
      } else {
        toast.success(t("queue.toast.done"), { id: `approve-${next.id}`, description: result.summary });
      }
    } catch (e) {
      toast.error(t("queue.toast.approveFailed"), { description: errorMessage(e) });
    }
  }, [client, t]);
}

/**
 * In-app updates, shared by the sidebar affordance, the update dialog, the palette and
 * Settings. Nothing installs without `install()`, which only the dialog's primary button calls.
 */
export function useUpdater() {
  const { t } = useT();
  const status = useUpdateStatus();
  const checkM = useApiMutation("update_check");
  const installM = useApiMutation("update_install");
  const skipM = useApiMutation("update_skip_version");
  const dismissM = useApiMutation("update_dismiss");

  /** Manual check. `report` = toast the outcome (palette); Settings shows it inline. */
  const check = useCallback(
    async (opts?: { report?: boolean }) => {
      try {
        const result = await checkM.mutateAsync({});
        if (result.state === "available" || result.state === "unsupported") setUi({ updateOpen: true });
        else if (opts?.report && result.state === "up_to_date") {
          toast.success(t("update.upToDate"), { id: "update-check", description: t("update.upToDateBody", { version: result.current_version }) });
        } else if (opts?.report && result.state === "error") {
          toast.error(t("update.checkFailed"), { id: "update-check", description: result.message });
        }
        return result;
      } catch (e) {
        toast.error(t("update.checkFailed"), { id: "update-check", description: errorMessage(e) });
        return null;
      }
    },
    [checkM, t],
  );

  const install = useCallback(() => {
    installM.mutate({}, { onError: (e) => toast.error(t("update.installFailed"), { description: errorMessage(e) }) });
  }, [installM, t]);

  const skip = useCallback(
    (version: string | null) =>
      skipM.mutateAsync({}).then(
        () => {
          setUi({ updateOpen: false });
          if (version) toast.info(t("update.skipped", { version }), { description: t("update.skippedBody") });
        },
        (e: unknown) => toast.error(t("update.skipFailed"), { description: errorMessage(e) }),
      ),
    [skipM, t],
  );

  /** "Più tardi": closes the dialog; the release stays offered in the sidebar. */
  const later = useCallback(() => {
    setUi({ updateOpen: false });
    dismissM.mutate({});
  }, [dismissM]);

  return {
    status: status.data,
    check,
    checking: checkM.isPending || status.data?.state === "checking",
    install,
    installing: installM.isPending,
    skip,
    skipping: skipM.isPending,
    later,
  };
}
