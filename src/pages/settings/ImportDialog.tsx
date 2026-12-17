import { useEffect, useRef, useState } from "react";
import { CircleCheck, FileJson, GitMerge, Lock, Replace, TriangleAlert } from "lucide-react";
import { RadioGroup } from "radix-ui";
import { cn } from "@/lib/cn";
import { useLocalT, useT } from "@/i18n";
import { errorMessage, isApiError } from "@/lib/api";
import { formatDateTime } from "@/lib/format";
import { useApiMutation } from "@/lib/api/hooks";
import type { ImportConflict, ImportCounts, ImportMode, ImportReport, ImportSelection } from "@/lib/api/types";
import { Badge, Button, Checkbox, Dialog, FormField, Input, toast } from "@/components/ui";
import { settingsMessages, type SettingsKey } from "./messages";

type Step = "review" | "confirm" | "done";

const COUNT_ROWS: { key: Exclude<keyof ImportCounts, "taggings">; label: SettingsKey }[] = [
  { key: "mail_accounts", label: "countMail" },
  { key: "folders", label: "countFolders" },
  { key: "categories", label: "countCategories" },
  { key: "api_keys", label: "countKeys" },
  { key: "tool_settings", label: "countTools" },
  { key: "auto_rules", label: "countRules" },
  { key: "guidelines", label: "countGuidelines" },
  { key: "tags", label: "countTags" },
  { key: "secrets", label: "countSecrets" },
];

const KIND_LABEL: Record<ImportConflict["kind"], SettingsKey> = {
  tag: "kindTag",
  category: "kindCategory",
  mail_account: "kindMail",
  folder: "kindFolder",
  api_key: "kindKey",
  auto_rule: "kindRule",
  guideline: "kindGuideline",
};

function baseName(path: string): string {
  return path.split(/[\\/]/).pop() || path;
}

/** Two-step import: review what the file contains, choose merge or replace, confirm, apply. */
export function ImportDialog({ selection, onClose }: { selection: ImportSelection | null; onClose: () => void }) {
  const lt = useLocalT(settingsMessages);
  const { t, language } = useT();
  const [step, setStep] = useState<Step>("review");
  const [mode, setMode] = useState<ImportMode>("merge");
  const [pass, setPass] = useState("");
  const [backupFirst, setBackupFirst] = useState(true);
  const [passError, setPassError] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [report, setReport] = useState<ImportReport | null>(null);
  const [busy, setBusy] = useState(false);
  const topRef = useRef<HTMLDivElement>(null);
  const backup = useApiMutation("backup_now");
  const apply = useApiMutation("config_import_apply");

  // A new file starts from scratch.
  useEffect(() => {
    if (selection) {
      setStep("review");
      setMode("merge");
      setPass("");
      setBackupFirst(true);
      setPassError(null);
      setError(null);
      setReport(null);
    }
  }, [selection]);

  // Autofocus on the passphrase field scrolls the body down: show the top of the review instead.
  useEffect(() => {
    const id = window.setTimeout(() => {
      const body = topRef.current?.parentElement;
      if (body && step === "review") body.scrollTop = 0;
    }, 60);
    return () => window.clearTimeout(id);
  }, [step, selection]);

  if (!selection) return null;
  const { preview } = selection;
  const replace = mode === "replace";
  const nonEmpty = COUNT_ROWS.filter((r) => preview.counts[r.key] > 0);

  const run = async () => {
    setBusy(true);
    setError(null);
    setPassError(null);
    try {
      if (backupFirst) await backup.mutateAsync({});
      const result = await apply.mutateAsync({ path: selection.path, mode, passphrase: pass.trim() ? pass : null });
      setReport(result);
      setStep("done");
      toast.success(lt("importDoneTitle"));
    } catch (e) {
      if (isApiError(e) && e.code === "wrong_passphrase") {
        setPassError(lt("wrongPassphrase"));
        setStep("review");
      } else {
        setError(errorMessage(e));
      }
    } finally {
      setBusy(false);
    }
  };

  const title = step === "done" ? lt("importDoneTitle") : step === "confirm" ? (replace ? lt("confirmReplaceTitle") : lt("confirmMergeTitle")) : lt("importReview");

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && !busy && onClose()}
      title={title}
      description={step === "review" ? lt("importReviewDesc") : step === "done" ? lt("importDoneBody") : undefined}
      icon={step === "done" ? <CircleCheck className="text-success" /> : <FileJson />}
      size="md"
      dismissOnOutside={step === "done"}
      footer={
        step === "review" ? (
          <>
            <Button variant="secondary" onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button variant="primary" onClick={() => setStep("confirm")}>
              {lt("continue")}
            </Button>
          </>
        ) : step === "confirm" ? (
          <>
            <Button variant="secondary" disabled={busy} onClick={() => setStep("review")}>
              {lt("back")}
            </Button>
            <Button variant={replace ? "danger" : "primary"} loading={busy} onClick={() => void run()}>
              {busy ? lt("importing") : replace ? lt("importApplyReplace") : lt("importApply")}
            </Button>
          </>
        ) : (
          <Button variant="primary" onClick={onClose}>
            {t("common.done")}
          </Button>
        )
      }
    >
      {step === "review" ? (
        <div ref={topRef} className="flex flex-col gap-5">
          <div className="rounded-lg border border-border bg-surface-2 px-3 py-2.5">
            <p className="truncate text-base font-medium text-fg" title={selection.path}>
              {baseName(selection.path)}
            </p>
            <p className="text-sm text-fg-subtle">
              {lt("importExportedAt", { date: formatDateTime(preview.exported_at, language) })} · {lt("importFromVersion", { version: preview.app_version })}
            </p>
          </div>

          <div>
            <h3 className="mb-2 text-sm font-semibold text-fg-muted">{lt("importCounts")}</h3>
            <CountChips rows={nonEmpty} counts={preview.counts} />
          </div>

          {preview.warnings.length > 0 ? (
            <div role="note" className="flex gap-2.5 rounded-lg bg-pending-soft px-3 py-2.5 text-sm text-pending-fg">
              <TriangleAlert className="mt-0.5 size-4 shrink-0" />
              <ul className="flex flex-col gap-1">
                {preview.warnings.map((w) => (
                  <li key={w}>{w}</li>
                ))}
              </ul>
            </div>
          ) : null}

          <div>
            <h3 className="mb-2 text-sm font-semibold text-fg-muted">{lt("importMode")}</h3>
            <RadioGroup.Root value={mode} onValueChange={(v) => setMode(v as ImportMode)} className="grid gap-2 min-[560px]:grid-cols-2" aria-label={lt("importMode")}>
              <ModeCard value="merge" icon={<GitMerge />} title={lt("modeMerge")} body={lt("modeMergeDesc")} selected={!replace} />
              <ModeCard value="replace" icon={<Replace />} title={lt("modeReplace")} body={lt("modeReplaceDesc")} selected={replace} danger />
            </RadioGroup.Root>
          </div>

          {replace ? (
            <p className="text-sm text-fg-subtle">{lt("replaceConflictsNote")}</p>
          ) : preview.conflicts.length === 0 ? (
            <p className="text-sm text-fg-subtle">{lt("noConflicts")}</p>
          ) : (
            <div>
              <p className="mb-1.5 text-sm font-medium text-fg">{lt(preview.conflicts.length === 1 ? "conflicts_one" : "conflicts_other", { count: preview.conflicts.length })}</p>
              <ul className="max-h-36 divide-y divide-border overflow-y-auto rounded-lg border border-border">
                {preview.conflicts.map((c) => (
                  <li key={`${c.kind}-${c.id}`} className="flex items-center gap-2 px-3 py-1.5 text-sm">
                    <Badge size="sm">{lt(KIND_LABEL[c.kind])}</Badge>
                    <span className="min-w-0 flex-1 truncate text-fg">{c.name}</span>
                    <span className="text-xs text-fg-subtle">{c.resolution === "update_existing" ? lt("conflictUpdate") : lt("conflictMerge")}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}

          {preview.has_secrets ? (
            <FormField label={lt("filePassphrase")} htmlFor="imp-pass" hint={lt("secretsInFileHint")} error={passError}>
              <Input id="imp-pass" type="password" autoComplete="off" leading={<Lock />} value={pass} invalid={!!passError} placeholder={lt("secretsInFile")} onChange={(e) => { setPass(e.target.value); setPassError(null); }} />
            </FormField>
          ) : null}
        </div>
      ) : step === "confirm" ? (
        <div className="flex flex-col gap-4">
          <p className={cn("text-base", replace ? "text-fg" : "text-fg-muted")}>{replace ? lt("confirmReplaceBody") : lt("confirmMergeBody")}</p>
          <Checkbox checked={backupFirst} onCheckedChange={(v) => setBackupFirst(v === true)} label={lt("backupFirst")} description={lt("backupFirstDesc")} />
          {error ? (
            <p role="alert" className="rounded-lg bg-danger-soft px-3 py-2 text-sm text-danger-fg selectable">
              {error}
            </p>
          ) : null}
        </div>
      ) : report ? (
        <div className="flex flex-col gap-4">
          <CountChips rows={COUNT_ROWS.filter((r) => report.counts[r.key] > 0)} counts={report.counts} />
          {report.warnings.length > 0 ? (
            <div role="note" className="flex gap-2.5 rounded-lg bg-pending-soft px-3 py-2.5 text-sm text-pending-fg">
              <TriangleAlert className="mt-0.5 size-4 shrink-0" />
              <ul className="flex flex-col gap-1">
                {report.warnings.map((w) => (
                  <li key={w}>{w}</li>
                ))}
              </ul>
            </div>
          ) : null}
          {report.counts.secrets === 0 && preview.has_secrets ? <p className="text-sm text-fg-subtle">{lt("importMissingSecrets")}</p> : null}
        </div>
      ) : null}
    </Dialog>
  );
}

function ModeCard({ value, icon, title, body, selected, danger }: { value: ImportMode; icon: React.ReactNode; title: string; body: string; selected: boolean; danger?: boolean }) {
  return (
    <RadioGroup.Item
      value={value}
      className={cn(
        "flex flex-col gap-1 rounded-lg border p-3 text-left transition-colors duration-(--duration-fast)",
        "focus-visible:ring-3 focus-visible:ring-primary/30 focus-visible:outline-none",
        selected ? (danger ? "border-danger bg-danger-soft" : "border-primary bg-primary-soft") : "border-border-strong bg-surface hover:border-fg-faint",
      )}
    >
      <span className={cn("flex items-center gap-2 font-medium [&_svg]:size-4", selected ? (danger ? "text-danger-fg" : "text-primary-soft-fg") : "text-fg")}>
        {icon}
        {title}
      </span>
      <span className="text-sm text-fg-subtle">{body}</span>
    </RadioGroup.Item>
  );
}

function CountChips({ rows, counts }: { rows: typeof COUNT_ROWS; counts: ImportCounts }) {
  const lt = useLocalT(settingsMessages);
  return (
    <ul className="flex flex-wrap gap-1.5">
      {rows.map((r) => (
        <li key={r.key} className="flex items-baseline gap-1.5 rounded-md border border-border bg-surface-2 px-2.5 py-1">
          <span className="font-display text-md font-bold text-fg tabular">{counts[r.key]}</span>
          <span className="text-sm text-fg-subtle">{lt(r.label)}</span>
        </li>
      ))}
    </ul>
  );
}
