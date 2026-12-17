import { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Ban, Eye, Hand, Lock, Zap } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { qk, useApiMutation } from "@/lib/api/hooks";
import type { ToolApproval, ToolInfo } from "@/lib/api/types";
import { familyTileClass, toolMeta } from "@/lib/tools";
import { Badge, ConfirmDialog, SegmentedControl, Switch, TagPicker, Tooltip, toast } from "@/components/ui";
import { messages, toolHelp } from "./messages";

interface Snapshot {
  prev?: ToolInfo[];
}

/** Optimistic update of the tools cache; rolls back and reports on failure. */
function useToolMutations() {
  const qc = useQueryClient();
  const lt = useLocalT(messages);

  const patchCache = (name: string, change: Partial<ToolInfo>): Snapshot => {
    const prev = qc.getQueryData<ToolInfo[]>(qk.tools);
    qc.setQueryData<ToolInfo[]>(qk.tools, (old) => old?.map((x) => (x.name === name ? { ...x, ...change } : x)));
    return { prev };
  };
  const rollback = (snap: unknown) => {
    const prev = (snap as Snapshot | undefined)?.prev;
    if (prev) qc.setQueryData(qk.tools, prev);
  };

  const update = useApiMutation("tool_update", {
    onMutate: async ({ name, patch }) => {
      await qc.cancelQueries({ queryKey: qk.tools });
      return patchCache(name, {
        ...(patch.enabled !== null && patch.enabled !== undefined ? { enabled: patch.enabled } : {}),
        ...(patch.approval ? { approval: patch.approval } : {}),
      });
    },
    onError: (e, _v, snap) => {
      rollback(snap);
      toast.error(lt("updateFailed"), { description: errorMessage(e) });
    },
  });

  const setTags = useApiMutation("tags_set_for_target", {
    onMutate: async ({ target_id, tag_ids }) => {
      await qc.cancelQueries({ queryKey: qk.tools });
      return patchCache(target_id, { tag_ids });
    },
    onError: (e, _v, snap) => {
      rollback(snap);
      toast.error(lt("tagsFailed"), { description: errorMessage(e) });
    },
  });

  return { update, setTags };
}

export interface ToolRowProps {
  tool: ToolInfo;
}

export function ToolRow({ tool }: ToolRowProps) {
  const { t, language } = useT();
  const lt = useLocalT(messages);
  const { update, setTags } = useToolMutations();
  const [confirmAuto, setConfirmAuto] = useState(false);

  const meta = toolMeta(tool.name);
  const Icon = meta.icon;
  const label = meta.label ? t(meta.label) : tool.title;
  const help = toolHelp(language, tool.name) ?? tool.description;
  const isExecute = tool.kind === "execute";
  const off = !tool.enabled;

  const changeApproval = (value: ToolApproval) => {
    if (value === tool.approval) return;
    if (value === "auto") setConfirmAuto(true);
    else update.mutate({ name: tool.name, patch: { approval: value } });
  };

  const policyHint =
    off ? lt("approval.disabledHint") : tool.approval === "ask" ? lt("approval.askHint") : tool.approval === "auto" ? lt("approval.autoHint") : lt("approval.blockHint");

  return (
    <li className="px-4 py-3.5" data-tool={tool.name}>
      <div className="flex items-start gap-3">
        <div className={cn("mt-0.5 flex size-9 shrink-0 items-center justify-center rounded-lg [&_svg]:size-[18px]", familyTileClass(meta.family, meta.destructive), off && "opacity-50")}>
          <Icon />
        </div>
        <div className={cn("min-w-0 flex-1", off && "opacity-70")}>
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
            <h3 className="font-display text-md font-bold text-fg">{label}</h3>
            <Tooltip content={isExecute ? lt("badge.executeHint") : lt("badge.readHint")}>
              <Badge tone={isExecute ? "pending" : "neutral"} size="sm" icon={isExecute ? <Zap /> : <Eye />}>
                {isExecute ? lt("badge.execute") : lt("badge.read")}
              </Badge>
            </Tooltip>
            <code className="font-mono text-xs text-fg-subtle selectable">{tool.name}</code>
          </div>
          <p className="mt-1 text-base text-fg-muted">{help}</p>
        </div>
        <div className="shrink-0 pt-1">
          {tool.system ? (
            <Tooltip content={lt("switch.system")} side="left">
              <span tabIndex={0} role="img" aria-label={lt("switch.system")} className="flex h-5 items-center gap-1.5 rounded text-xs text-fg-subtle">
                <Lock className="size-3.5" />
                {t("common.enabled")}
              </span>
            </Tooltip>
          ) : (
            <Switch
              checked={tool.enabled}
              onCheckedChange={(enabled) => update.mutate({ name: tool.name, patch: { enabled } })}
              aria-label={lt("switch.label", { name: label })}
            />
          )}
        </div>
      </div>

      <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-2.5 pl-12">
        {isExecute ? (
          <div className="flex min-w-0 flex-wrap items-center gap-2.5">
            <SegmentedControl<ToolApproval>
              size="sm"
              aria-label={`${lt("approval.label")}: ${label}`}
              value={tool.approval}
              onValueChange={changeApproval}
              options={[
                { value: "ask", label: lt("approval.ask"), icon: <Hand />, disabled: off },
                { value: "auto", label: lt("approval.auto"), icon: <Zap />, disabled: off },
                { value: "block", label: lt("approval.block"), icon: <Ban />, disabled: off },
              ]}
            />
            <span
              className={cn(
                "text-sm",
                !off && tool.approval === "auto" ? "font-medium text-pending-fg" : !off && tool.approval === "block" ? "text-danger-fg" : "text-fg-subtle",
              )}
            >
              {policyHint}
            </span>
          </div>
        ) : null}
        <div className={cn("flex min-w-0 items-center gap-2", isExecute && "ml-auto")}>
          <TagPicker
            value={tool.tag_ids}
            onChange={(ids) => setTags.mutate({ target_kind: "tool", target_id: tool.name, tag_ids: ids })}
            placeholder={lt("tags.add")}
            allowCreate
          />
        </div>
      </div>

      <ConfirmDialog
        open={confirmAuto}
        onOpenChange={setConfirmAuto}
        title={lt("auto.title", { name: label })}
        description={lt("auto.body")}
        confirmLabel={lt("auto.confirm")}
        onConfirm={async () => {
          await update.mutateAsync({ name: tool.name, patch: { approval: "auto" } });
        }}
      />
    </li>
  );
}
