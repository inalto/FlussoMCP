import { useMemo, useState } from "react";
import { AlertTriangle, Repeat, Trash2 } from "lucide-react";
import { ruleRiskKey, ruleScopeKey } from "@/lib/rules";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiKeys, useApiMutation, useFolders, useMailAccounts, useTelegramChats } from "@/lib/api/hooks";
import type { AutoRule } from "@/lib/api/types";
import { formatRelative } from "@/lib/format";
import { useNow } from "@/lib/hooks";
import { navigate } from "@/lib/router";
import { familyTileClass, toolMeta } from "@/lib/tools";
import { cn } from "@/lib/cn";
import { Badge, Button, Card, ConfirmDialog, EmptyState, IconButton, Section, Switch, Tooltip, toast } from "@/components/ui";
import { messages } from "./messages";

export function RulesSection({ rules }: { rules: AutoRule[] }) {
  const { t, language } = useT();
  const lt = useLocalT(messages);
  const now = useNow(30_000);
  const { data: keys } = useApiKeys();
  const { data: folders } = useFolders();
  const { data: accounts } = useMailAccounts();
  const hasChatRule = (rules ?? []).some((x) => x.resource_kind === "telegram_chat");
  const { data: chats } = useTelegramChats({ enabled: hasChatRule });
  const [toDelete, setToDelete] = useState<AutoRule | null>(null);

  const toggle = useApiMutation("auto_rule_set_enabled", {
    onError: (e) => toast.error(lt("rules.failed"), { description: errorMessage(e) }),
  });
  const remove = useApiMutation("auto_rule_delete", {
    onSuccess: () => toast.success(lt("rules.deleted")),
    onError: (e) => toast.error(t("common.deleteError"), { description: errorMessage(e) }),
  });

  const describe = useMemo(() => {
    return (rule: AutoRule) => {
      const key = rule.api_key_id ? keys?.find((k) => k.id === rule.api_key_id) : null;
      const who = rule.api_key_id ? lt("rules.fromKey", { name: key?.name ?? lt("rules.missing") }) : lt("rules.anyKey");
      let where = lt("rules.anyResource");
      if (rule.resource_kind === "folder") {
        where = lt("rules.onFolder", { name: folders?.find((f) => f.id === rule.resource_id)?.name ?? lt("rules.missing") });
      } else if (rule.resource_kind === "mail_account") {
        where = lt("rules.onAccount", { name: accounts?.find((a) => a.id === rule.resource_id)?.name ?? lt("rules.missing") });
      } else if (rule.resource_kind === "telegram_chat") {
        where = lt("rules.onChat", { name: chats?.find((c) => c.id === rule.resource_id)?.title ?? lt("rules.missing") });
      }
      return { who, where };
    };
  }, [keys, folders, accounts, chats, lt]);

  const hitsText = (n: number) => (n === 0 ? lt("rules.hits.zero") : n === 1 ? lt("rules.hits.one") : lt("rules.hits.other", { count: n }));

  const deleteInfo = toDelete ? describe(toDelete) : null;
  const deleteMeta = toolMeta(toDelete?.tool);

  return (
    <Section title={lt("rules.title")} description={lt("rules.description")} card={false}>
      {rules.length === 0 ? (
        <Card>
          <EmptyState
            size="sm"
            icon={<Repeat />}
            title={lt("rules.emptyTitle")}
            description={lt("rules.emptyBody")}
            actions={
              <Button variant="secondary" size="sm" onClick={() => navigate("queue")}>
                {lt("rules.emptyAction")}
              </Button>
            }
          />
        </Card>
      ) : (
        <Card>
          <ul className="divide-y divide-border">
            {rules.map((rule) => {
              const meta = toolMeta(rule.tool);
              const Icon = meta.icon;
              const label = meta.label ? t(meta.label) : rule.tool;
              const { who, where } = describe(rule);
              const riskKey = ruleRiskKey(rule.tool);
              return (
                <li key={rule.id} className="flex items-center gap-3 px-4 py-3">
                  <div className={cn("flex size-8 shrink-0 items-center justify-center rounded-lg [&_svg]:size-4", familyTileClass(meta.family, meta.destructive), !rule.enabled && "opacity-50")}>
                    <Icon />
                  </div>
                  <div className={cn("min-w-0 flex-1", !rule.enabled && "opacity-70")}>
                    <div className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                      <span className="text-base font-medium text-fg">{label}</span>
                      {!rule.enabled ? <Badge size="sm">{lt("rules.disabledBadge")}</Badge> : null}
                      {riskKey && rule.enabled ? (
                        <Tooltip content={t(riskKey)}>
                          <span tabIndex={0} className="inline-flex rounded-full outline-none focus-visible:ring-2 focus-visible:ring-danger/50">
                            <Badge tone="danger" size="sm" icon={<AlertTriangle />}>
                              {lt("rules.riskBadge")}
                            </Badge>
                          </span>
                        </Tooltip>
                      ) : null}
                    </div>
                    <p className="text-sm text-fg-muted">
                      {who} · {where}
                    </p>
                    <p className="text-sm text-fg-subtle">{lt("rules.breadth", { scope: t(ruleScopeKey(rule.tool)) })}</p>
                    {rule.note ? <p className="mt-0.5 truncate text-sm text-fg-subtle italic">{rule.note}</p> : null}
                  </div>
                  <div className="hidden shrink-0 text-right text-sm sm:block">
                    <div className="font-medium text-fg-muted tabular">{hitsText(rule.hits)}</div>
                    <div className="text-xs text-fg-subtle">{lt("rules.created", { when: formatRelative(rule.created_at, now, language) })}</div>
                  </div>
                  <Switch
                    checked={rule.enabled}
                    onCheckedChange={(enabled) => toggle.mutate({ id: rule.id, enabled })}
                    aria-label={lt("rules.switch", { name: label })}
                  />
                  <IconButton label={lt("rules.delete")} icon={<Trash2 />} variant="ghost" onClick={() => setToDelete(rule)} />
                </li>
              );
            })}
          </ul>
        </Card>
      )}

      <ConfirmDialog
        open={!!toDelete}
        onOpenChange={(open) => !open && setToDelete(null)}
        title={lt("rules.deleteTitle")}
        description={
          toDelete && deleteInfo
            ? lt("rules.deleteBody", {
                tool: deleteMeta.label ? t(deleteMeta.label) : toDelete.tool,
                who: deleteInfo.who,
                where: deleteInfo.where,
              })
            : undefined
        }
        confirmLabel={lt("rules.deleteConfirm")}
        onConfirm={async () => {
          if (toDelete) await remove.mutateAsync({ id: toDelete.id });
          setToDelete(null);
        }}
      />
    </Section>
  );
}
