import { useCallback } from "react";
import { useQueryClient, type InfiniteData, type QueryClient } from "@tanstack/react-query";
import { errorMessage, invoke } from "@/lib/api";
import { qk, useApiMutation } from "@/lib/api/hooks";
import type { Action, ActionFilter, ActionStatus, JsonValue, Page, RuleFromAction } from "@/lib/api/types";
import { toast } from "@/components/ui";
import { useT } from "@/i18n";
import { navigate } from "@/lib/router";

/** Apply a patch to an action in every cached list and detail, dropping it from lists whose filter no longer matches. */
export function patchActionInCaches(client: QueryClient, id: string, patch: Partial<Action>): void {
  const matches = (key: readonly unknown[], status: ActionStatus | undefined) => {
    const filter = key[2] as ActionFilter | undefined;
    return !status || !filter?.statuses?.length || filter.statuses.includes(status);
  };
  for (const [key, data] of client.getQueriesData<Page<Action>>({ queryKey: ["actions", "list"] })) {
    if (!data) continue;
    const keep = matches(key, patch.status);
    const had = data.items.some((a) => a.id === id);
    if (!had) continue;
    client.setQueryData<Page<Action>>(key, {
      ...data,
      items: keep ? data.items.map((a) => (a.id === id ? { ...a, ...patch } : a)) : data.items.filter((a) => a.id !== id),
      total: keep ? data.total : Math.max(0, data.total - 1),
    });
  }
  for (const [key, data] of client.getQueriesData<InfiniteData<Page<Action>>>({ queryKey: ["actions", "infinite"] })) {
    if (!data) continue;
    const keep = matches(key, patch.status);
    client.setQueryData<InfiniteData<Page<Action>>>(key, {
      ...data,
      pages: data.pages.map((p) => ({
        ...p,
        items: keep ? p.items.map((a) => (a.id === id ? { ...a, ...patch } : a)) : p.items.filter((a) => a.id !== id),
      })),
    });
  }
  client.setQueryData<Action>(qk.action(id), (old) => (old ? { ...old, ...patch } : old));
}

/** Queue operations with optimistic state, result toasts and the right follow-ups. */
export function useQueueActions() {
  const { t, tn } = useT();
  const client = useQueryClient();
  const approveM = useApiMutation("action_approve");
  const rejectM = useApiMutation("action_reject");
  const editM = useApiMutation("action_edit_approve");
  const bulkApproveM = useApiMutation("actions_approve_bulk");
  const bulkRejectM = useApiMutation("actions_reject_bulk");
  const ruleM = useApiMutation("action_create_rule");

  const openInHistory = useCallback((id: string) => navigate("queue", { tab: "history", id }), []);

  const reportResult = useCallback(
    (result: Action) => {
      client.setQueryData(qk.action(result.id), result);
      const view = { label: t("queue.toast.view"), onClick: () => openInHistory(result.id) };
      if (result.status === "failed") {
        toast({ id: `act-${result.id}`, tone: "danger", title: t("queue.toast.failed"), description: result.error ?? result.summary, action: view, duration: 9000 });
      } else if (result.status === "done") {
        toast({ id: `act-${result.id}`, tone: "success", title: t("queue.toast.done"), description: result.summary, action: view });
      } else {
        // Not run (expired, cancelled, still waiting): a warning, never a success.
        const ran = result.status === "approved" || result.status === "executing";
        toast({ id: `act-${result.id}`, tone: ran ? "info" : "warning", title: t(`status.${result.status}`), description: result.summary, action: view });
      }
    },
    [client, openInHistory, t],
  );

  const onActionError = useCallback(
    (title: string, id?: string) => (e: unknown) => {
      if (id) void client.invalidateQueries({ queryKey: qk.action(id) });
      void client.invalidateQueries({ queryKey: qk.actions });
      toast.error(title, { description: errorMessage(e) });
    },
    [client],
  );

  const approve = useCallback(
    (action: Action) => {
      patchActionInCaches(client, action.id, { status: "executing", decided_by: "user", decided_at: new Date().toISOString() });
      // mutateAsync, not mutate(…, callbacks): per-call callbacks of mutate() run only for the
      // latest call, so approving the next item before this one finishes would drop its result.
      approveM.mutateAsync({ id: action.id }).then(reportResult, onActionError(t("queue.toast.approveFailed"), action.id));
    },
    [approveM, client, onActionError, reportResult, t],
  );

  const reject = useCallback(
    (action: Action, note: string | null) =>
      rejectM.mutateAsync({ id: action.id, note }).then(
        (result) => {
          patchActionInCaches(client, action.id, result);
          toast({ id: `act-${action.id}`, title: t("queue.toast.rejected"), description: note ? t("queue.toast.rejectedWithNote") : t("queue.toast.rejectedNoNote") });
        },
        (e: unknown) => {
          onActionError(t("queue.toast.rejectFailed"), action.id)(e);
          throw e;
        },
      ),
    [client, onActionError, rejectM, t],
  );

  const editAndApprove = useCallback(
    (action: Action, args: JsonValue, note: string | null): Promise<void> => {
      patchActionInCaches(client, action.id, { status: "executing" });
      return editM.mutateAsync({ id: action.id, args, note }).then(reportResult, (e: unknown) => {
        onActionError(t("queue.toast.approveFailed"), action.id)(e);
        throw e;
      });
    },
    [client, editM, onActionError, reportResult, t],
  );

  const approveMany = useCallback(
    (ids: string[]) => {
      ids.forEach((id) => patchActionInCaches(client, id, { status: "executing" }));
      bulkApproveM.mutateAsync({ ids }).then((res) => {
        if (res.failed.length === 0) {
          toast.success(tn("queue.toast.bulkApproved", res.succeeded.length));
        } else {
          toast({
            tone: "warning",
            title: t("queue.toast.bulkPartial", { ok: res.succeeded.length, failed: res.failed.length }),
            description: res.failed.map((f) => f.error).slice(0, 3).join(" · "),
            duration: 9000,
          });
        }
      }, onActionError(t("queue.toast.approveFailed")));
    },
    [bulkApproveM, client, onActionError, t, tn],
  );

  const rejectMany = useCallback(
    (ids: string[], note: string | null) =>
      bulkRejectM.mutateAsync({ ids, note }).then(
        (res) => {
          res.succeeded.forEach((id) => patchActionInCaches(client, id, { status: "rejected", decision_note: note }));
          if (res.failed.length === 0) toast({ title: tn("queue.toast.bulkRejected", res.succeeded.length) });
          else toast({ tone: "warning", title: t("queue.toast.bulkRejectPartial", { ok: res.succeeded.length, failed: res.failed.length }) });
        },
        (e: unknown) => {
          onActionError(t("queue.toast.rejectFailed"))(e);
          throw e;
        },
      ),
    [bulkRejectM, client, onActionError, t, tn],
  );

  const createRule = useCallback(
    (action: Action, how: RuleFromAction, description: string): Promise<void> => {
      patchActionInCaches(client, action.id, { status: "executing" });
      return ruleM.mutateAsync({ id: action.id, how }).then(
        ({ rule, action: result }) => {
          toast({
            id: `rule-${rule.id}`,
            tone: "success",
            title: t("rule.created"),
            description,
            duration: 9000,
            action: {
              label: t("rule.undo"),
              onClick: () => {
                invoke("auto_rule_delete", { id: rule.id })
                  .then(() => {
                    void client.invalidateQueries({ queryKey: qk.autoRules });
                    toast.info(t("rule.undone"));
                  })
                  .catch((e: unknown) => toast.error(t("rule.undoFailed"), { description: errorMessage(e) }));
              },
            },
          });
          // The backend creates the rule only once the action is approved (if it is no longer
          // pending, the call fails and no rule exists). Running it may still fail (e.g. the
          // server refused the send): the returned action carries that outcome, reported apart.
          patchActionInCaches(client, action.id, result);
          reportResult(result);
        },
        (e: unknown) => {
          onActionError(t("rule.failed"), action.id)(e);
          throw e;
        },
      );
    },
    [client, onActionError, reportResult, ruleM, t],
  );

  return {
    approve,
    reject,
    editAndApprove,
    approveMany,
    rejectMany,
    createRule,
    busy: approveM.isPending || bulkApproveM.isPending,
  };
}
