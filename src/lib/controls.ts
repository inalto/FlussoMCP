/**
 * App-wide actions shared by the sidebar, the command palette and the queue page, so the
 * same control always behaves (and reports) the same way.
 */
import { useCallback } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { invoke, errorMessage } from "@/lib/api";
import { qk, useServerStatus, useSetAutoApprove, useSetServerPaused, useSettings, useUpdateSettings } from "@/lib/api/hooks";
import type { AutoApproveDuration, Theme } from "@/lib/api/types";
import { toast } from "@/components/ui/toast";
import { useT } from "@/i18n";
import { nextTheme, storedTheme } from "@/lib/theme";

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
