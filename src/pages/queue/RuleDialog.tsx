import { useEffect, useMemo, useState } from "react";
import { AlertTriangle, Repeat, ShieldCheck } from "lucide-react";
import { useT } from "@/i18n";
import { toolMeta } from "@/lib/tools";
import { ruleRiskKey, ruleScopeKey } from "@/lib/rules";
import type { Action } from "@/lib/api/types";
import { Button, Checkbox, Dialog, FormField, Input } from "@/components/ui";

export interface RuleDialogProps {
  action: Action | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onConfirm: (how: { same_key: boolean; same_resource: boolean; note: string | null }, description: string) => Promise<void>;
}

/** "Approva sempre azioni come questa": spells out exactly which rule is created. */
export function RuleDialog({ action, open, onOpenChange, onConfirm }: RuleDialogProps) {
  const { t } = useT();
  const [sameKey, setSameKey] = useState(true);
  const [sameResource, setSameResource] = useState(true);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (open) {
      setSameKey(true);
      setSameResource(true);
      setNote("");
    }
  }, [open]);

  const meta = toolMeta(action?.tool);
  const toolLabel = meta.label ? t(meta.label) : (action?.tool ?? "");
  const hasKey = !!action?.api_key_id;
  const hasResource = !!action?.resource_id;
  const resourceKindLabel = action?.resource_kind === "folder" ? t("rule.resource.folder") : t("rule.resource.mail_account");
  const riskKey = action ? ruleRiskKey(action.tool) : null;

  const sentence = useMemo(() => {
    if (!action) return "";
    const who = hasKey && sameKey ? t("rule.sentence.fromKey", { key: action.api_key_name ?? "" }) : t("rule.sentence.anyKey");
    const where =
      hasResource && sameResource
        ? t("rule.sentence.onResource", { kind: resourceKindLabel, name: action.resource_label ?? action.resource_id ?? "" })
        : t("rule.sentence.anyResource");
    return t("rule.sentence", { tool: toolLabel, who, where });
  }, [action, hasKey, hasResource, resourceKindLabel, sameKey, sameResource, t, toolLabel]);

  const submit = async () => {
    setBusy(true);
    try {
      await onConfirm({ same_key: hasKey && sameKey, same_resource: hasResource && sameResource, note: note.trim() || null }, sentence);
      onOpenChange(false);
    } catch {
      // reported by toast
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      icon={<Repeat />}
      title={t("rule.title")}
      description={t("rule.description")}
      size="md"
      footer={
        <>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button variant={riskKey ? "danger" : "primary"} loading={busy} icon={riskKey ? <AlertTriangle /> : <ShieldCheck />} onClick={() => void submit()}>
            {riskKey ? t("rule.confirmRisky") : t("rule.confirm")}
          </Button>
        </>
      }
    >
      {action ? (
        <div className="flex flex-col gap-4">
          <div className="flex flex-col gap-3 rounded-lg border border-border bg-surface-2 p-3.5">
            <div className="text-sm text-fg-muted">
              {t("rule.tool")}: <span className="font-mono text-fg">{action.tool}</span> <span className="text-fg-subtle">({toolLabel})</span>
            </div>
            <Checkbox
              checked={hasKey && sameKey}
              disabled={!hasKey}
              onCheckedChange={setSameKey}
              label={hasKey ? t("rule.sameKey", { key: action.api_key_name ?? "" }) : t("rule.noKey")}
              description={t("rule.sameKeyHint")}
            />
            <Checkbox
              checked={hasResource && sameResource}
              disabled={!hasResource}
              onCheckedChange={setSameResource}
              label={hasResource ? t("rule.sameResource", { kind: resourceKindLabel, name: action.resource_label ?? "" }) : t("rule.noResource")}
              description={t("rule.sameResourceHint")}
            />
          </div>

          <div className="rounded-lg border border-pending-border bg-pending-soft px-3.5 py-3 text-base text-pending-fg">
            <p className="font-medium">{sentence}</p>
            <p className="mt-1.5 text-sm">{t("rule.anyArgs", { scope: t(ruleScopeKey(action.tool)) })}</p>
            <p className="mt-1.5 text-sm opacity-90">{t("rule.alsoThis")}</p>
          </div>

          {riskKey ? (
            <div role="alert" className="flex gap-2.5 rounded-lg border border-danger/40 bg-danger-soft px-3.5 py-3 text-danger-fg">
              <AlertTriangle className="mt-0.5 size-4 shrink-0" aria-hidden />
              <div className="min-w-0">
                <p className="text-base font-semibold">{t("rule.riskTitle")}</p>
                <p className="mt-0.5 text-sm">{t(riskKey)}</p>
              </div>
            </div>
          ) : null}

          <FormField label={t("rule.note")} htmlFor="rule-note" hint={t("rule.noteHint")}>
            <Input id="rule-note" value={note} onChange={(e) => setNote(e.target.value)} placeholder={t("rule.notePlaceholder")} />
          </FormField>
        </div>
      ) : null}
    </Dialog>
  );
}
