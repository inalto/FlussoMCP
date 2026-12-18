import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertCircle, Check, PencilLine } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { invoke, errorMessage } from "@/lib/api";
import { useDebounced } from "@/lib/hooks";
import { prettyJson } from "@/lib/format";
import type { Action, JsonValue } from "@/lib/api/types";
import { Button, Dialog, DiffView, FormField, Input, KbdCombo, SegmentedControl, Skeleton, Switch, Textarea, makeUnifiedDiff } from "@/components/ui";
import { PreviewView } from "./previews";
import {
  addressesToText,
  bodyKey,
  changedKeys,
  editorKind,
  hasHtmlBody,
  invalidAddresses,
  isTransientError,
  isObject,
  TELEGRAM_TEXT_MAX,
  textLength,
  textToAddresses,
  withEditedBody,
  type JsonObject,
} from "./argsEditing";

export interface EditApproveDialogProps {
  action: Action | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onConfirm: (args: JsonValue, note: string | null) => Promise<void>;
}

export function EditApproveDialog({ action, open, onOpenChange, onConfirm }: EditApproveDialogProps) {
  const { t } = useT();
  const [args, setArgs] = useState<JsonValue>(null);
  const [jsonText, setJsonText] = useState("");
  const [jsonError, setJsonError] = useState<string | null>(null);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [tab, setTab] = useState<"preview" | "changes">("preview");

  const kind = action ? editorKind(action.tool, action.args) : "json";

  useEffect(() => {
    if (open && action) {
      setArgs(action.args);
      setJsonText(prettyJson(action.args));
      setJsonError(null);
      setNote("");
      setTab("preview");
    }
  }, [open, action]);

  const debouncedArgs = useDebounced(args, 400);
  const argsKey = useMemo(() => JSON.stringify(debouncedArgs), [debouncedArgs]);
  const preview = useQuery({
    queryKey: ["action-preview", action?.id, argsKey],
    queryFn: () => invoke("action_preview_args", { id: action?.id ?? "", args: debouncedArgs }),
    enabled: open && !!action && !jsonError && debouncedArgs !== null,
    retry: false,
    placeholderData: (prev) => prev,
  });

  const changes = action ? changedKeys(action.args, args) : [];
  const dirty = changes.length > 0;
  // Only a rejection of the arguments themselves blocks approval. A preview that could not reach
  // the mail or file server (timeout, network) says nothing about the edit: the backend checks
  // the arguments again on approval anyway.
  const previewUnavailable = preview.isError && isTransientError(preview.error);
  const invalid = !!jsonError || (preview.isError && !previewUnavailable);

  const submit = async () => {
    if (!action || invalid) return;
    setBusy(true);
    try {
      await onConfirm(args, note.trim() || null);
      onOpenChange(false);
    } catch {
      // reported by toast
    } finally {
      setBusy(false);
    }
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      void submit();
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      icon={<PencilLine />}
      title={t("edit.title")}
      description={action?.summary}
      size="xl"
      flush
      dismissOnOutside={false}
      footerStart={
        <span className="flex items-center gap-1.5">
          {dirty ? (
            <span className="font-medium text-pending-fg">{t("edit.changedCount", { count: changes.length })}</span>
          ) : (
            <span>{t("edit.noChanges")}</span>
          )}
          <span className="mx-1 text-fg-faint">·</span>
          <KbdCombo combo="mod+enter" /> {t("edit.submitHint")}
        </span>
      }
      footer={
        <>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" icon={<Check />} loading={busy} disabled={invalid} onClick={() => void submit()}>
            {dirty ? t("edit.confirmChanged") : t("edit.confirm")}
          </Button>
        </>
      }
    >
      {action ? (
        <div className="grid min-h-[min(560px,calc(100vh-220px))] grid-cols-[minmax(0,5fr)_minmax(0,6fr)]" onKeyDown={onKeyDown}>
          {/* Editor */}
          <div className="flex min-h-0 flex-col gap-4 overflow-y-auto border-r border-border px-5 py-4">
            {kind === "email" && isObject(args) ? (
              <EmailEditor tool={action.tool} original={action.args as JsonObject} args={args} onChange={setArgs} />
            ) : kind === "file" && isObject(args) ? (
              <FileEditor args={args} onChange={setArgs} />
            ) : kind === "telegram" && isObject(args) ? (
              <TelegramEditor chatTitle={action.preview?.type === "telegram" ? action.preview.chat_title : null} args={args} onChange={setArgs} />
            ) : (
              <FormField label={t("edit.json")} htmlFor="edit-json" error={jsonError} hint={t("edit.jsonHint")} className="flex-1">
                <Textarea
                  id="edit-json"
                  mono
                  spellCheck={false}
                  value={jsonText}
                  className="min-h-[360px] flex-1"
                  onChange={(e) => {
                    setJsonText(e.target.value);
                    try {
                      setArgs(JSON.parse(e.target.value) as JsonValue);
                      setJsonError(null);
                    } catch (err) {
                      setJsonError(err instanceof Error ? err.message : String(err));
                    }
                  }}
                />
              </FormField>
            )}
            <FormField label={t("edit.note")} htmlFor="edit-note" hint={t("edit.noteHint")}>
              <Input id="edit-note" value={note} onChange={(e) => setNote(e.target.value)} placeholder={t("edit.notePlaceholder")} />
            </FormField>
          </div>

          {/* Preview / changes */}
          <div className="flex min-h-0 flex-col bg-bg">
            <div className="flex items-center gap-2 border-b border-border px-5 py-2.5">
              <SegmentedControl
                size="sm"
                aria-label={t("edit.view")}
                value={tab}
                onValueChange={setTab}
                options={[
                  { value: "preview", label: t("edit.tab.preview") },
                  { value: "changes", label: t("edit.tab.changes"), count: changes.length },
                ]}
              />
              {preview.isFetching ? <span className="text-xs text-fg-subtle">{t("edit.updating")}</span> : null}
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
              {tab === "preview" ? (
                previewUnavailable ? (
                  <div role="status" className="flex gap-2.5 rounded-lg border border-pending-border bg-pending-soft px-3.5 py-3 text-base text-pending-fg">
                    <AlertCircle className="mt-0.5 size-4 shrink-0" />
                    <div className="min-w-0 flex-1">
                      <div className="font-medium">{t("edit.previewUnavailable")}</div>
                      <div className="mt-0.5 text-sm">{t("edit.previewUnavailableHint")}</div>
                      <div className="mt-0.5 text-sm opacity-80">{errorMessage(preview.error)}</div>
                      <Button size="sm" className="mt-2" loading={preview.isFetching} onClick={() => void preview.refetch()}>
                        {t("common.retry")}
                      </Button>
                    </div>
                  </div>
                ) : preview.isError ? (
                  <div role="alert" className="flex gap-2.5 rounded-lg border border-danger/40 bg-danger-soft px-3.5 py-3 text-base text-danger-fg">
                    <AlertCircle className="mt-0.5 size-4 shrink-0" />
                    <div>
                      <div className="font-medium">{t("edit.invalid")}</div>
                      <div className="mt-0.5 text-sm">{errorMessage(preview.error)}</div>
                    </div>
                  </div>
                ) : preview.data?.preview ? (
                  <div className={cn("transition-opacity", preview.isFetching && "opacity-70")}>
                    <PreviewView preview={preview.data.preview} />
                  </div>
                ) : preview.data ? (
                  <p className="text-base text-fg-muted">{preview.data.summary}</p>
                ) : (
                  <div className="flex flex-col gap-3">
                    <Skeleton className="h-24" />
                    <Skeleton className="h-48" />
                  </div>
                )
              ) : (
                <ChangesView before={action.args} after={args} />
              )}
            </div>
          </div>
        </div>
      ) : null}
    </Dialog>
  );
}

// ---------------------------------------------------------------------------------------------
// Editors
// ---------------------------------------------------------------------------------------------

function EmailEditor({ tool, original, args, onChange }: { tool: string; original: JsonObject; args: JsonObject; onChange: (a: JsonObject) => void }) {
  const { t } = useT();
  const bKey = bodyKey(args) ?? "body";
  const isReply = tool === "mail_reply";
  const [to, setTo] = useState(() => addressesToText(args.to));
  const [cc, setCc] = useState(() => addressesToText(args.cc));
  const [bcc, setBcc] = useState(() => addressesToText(args.bcc));

  const setAddr = (key: "to" | "cc" | "bcc", text: string, setter: (s: string) => void) => {
    setter(text);
    const next = { ...args };
    if (text.trim() === "" && original[key] === undefined) delete next[key];
    else next[key] = textToAddresses(text, original[key]);
    onChange(next);
  };

  const field = (key: "to" | "cc" | "bcc", label: string, value: string, setter: (s: string) => void) => {
    const bad = invalidAddresses(value);
    return (
      <FormField label={label} htmlFor={`edit-${key}`} error={bad.length ? t("edit.badAddress", { list: bad.join(", ") }) : undefined}>
        <Input id={`edit-${key}`} value={value} invalid={bad.length > 0} onChange={(e) => setAddr(key, e.target.value, setter)} placeholder="nome@esempio.it, …" />
      </FormField>
    );
  };

  return (
    <>
      {!isReply || original.to !== undefined ? field("to", t("email.to"), to, setTo) : null}
      {!isReply ? (
        <div className="grid grid-cols-2 gap-3">
          {field("cc", t("email.cc"), cc, setCc)}
          {field("bcc", t("email.bcc"), bcc, setBcc)}
        </div>
      ) : null}
      {typeof args.subject === "string" ? (
        <FormField label={t("email.subject")} htmlFor="edit-subject" error={args.subject.trim() === "" ? t("edit.subjectRequired") : undefined}>
          <Input id="edit-subject" value={args.subject} onChange={(e) => onChange({ ...args, subject: e.target.value })} />
        </FormField>
      ) : null}
      <FormField label={isReply ? t("edit.replyBody") : t("email.body")} htmlFor="edit-body" hint={isReply ? t("edit.replyHint") : undefined} className="flex-1">
        <Textarea id="edit-body" rows={14} className="min-h-[240px] flex-1" value={String(args[bKey] ?? "")} onChange={(e) => onChange(withEditedBody(original, args, bKey, e.target.value))} />
      </FormField>
      {hasHtmlBody(original) ? (
        <p role="note" className="flex gap-2 rounded-lg bg-pending-soft px-3 py-2.5 text-sm text-pending-fg">
          <AlertCircle className="mt-0.5 size-4 shrink-0" />
          {hasHtmlBody(args) ? t("edit.htmlBody") : t("edit.htmlDropped")}
        </p>
      ) : null}
    </>
  );
}

function FileEditor({ args, onChange }: { args: JsonObject; onChange: (a: JsonObject) => void }) {
  const { t } = useT();
  const path = String(args.path ?? "");
  return (
    <>
      <FormField label={t("edit.path")} htmlFor="edit-path" hint={t("edit.pathHint")} error={path.trim() === "" ? t("edit.pathRequired") : undefined}>
        <Input id="edit-path" mono value={path} onChange={(e) => onChange({ ...args, path: e.target.value })} />
      </FormField>
      <FormField label={t("edit.content")} htmlFor="edit-content" className="flex-1">
        <Textarea
          id="edit-content"
          mono
          spellCheck={false}
          wrap="off"
          className="min-h-[340px] flex-1 whitespace-pre"
          value={String(args.content ?? "")}
          onChange={(e) => onChange({ ...args, content: e.target.value })}
          onKeyDown={(e) => {
            // Tab inserts two spaces instead of leaving the editor.
            if (e.key === "Tab" && !e.shiftKey && !e.ctrlKey && !e.metaKey) {
              e.preventDefault();
              const el = e.currentTarget;
              const { selectionStart: s, selectionEnd: end, value } = el;
              const next = `${value.slice(0, s)}  ${value.slice(end)}`;
              onChange({ ...args, content: next });
              requestAnimationFrame(() => el.setSelectionRange(s + 2, s + 2));
            }
          }}
        />
      </FormField>
    </>
  );
}

/** Text of a Telegram message. The chat is fixed: a wrong destination is a reason to reject. */
function TelegramEditor({ chatTitle, args, onChange }: { chatTitle: string | null; args: JsonObject; onChange: (a: JsonObject) => void }) {
  const { t } = useT();
  const text = String(args.text ?? "");
  const count = textLength(text);
  const error = text.trim() === "" ? t("edit.tgTextRequired") : count > TELEGRAM_TEXT_MAX ? t("edit.tgTooLong", { max: TELEGRAM_TEXT_MAX }) : undefined;
  return (
    <>
      {/* Not a field: nothing to type, and the focus must start on the text. */}
      <div className="flex flex-col gap-1.5">
        <p className="text-sm font-medium text-fg-muted">{t("edit.tgChat")}</p>
        <p className="selectable truncate rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-base text-fg">{chatTitle ?? String(args.chat ?? "")}</p>
        <p className="text-sm text-fg-subtle">{t("edit.tgChatHint")}</p>
      </div>
      <FormField
        label={t("edit.tgText")}
        htmlFor="edit-tg-text"
        error={error}
        aside={<span className={cn("tabular", count > TELEGRAM_TEXT_MAX ? "text-danger-fg" : "text-fg-subtle")}>{t("edit.tgCount", { count, max: TELEGRAM_TEXT_MAX })}</span>}
        className="flex-1"
      >
        <Textarea id="edit-tg-text" value={text} invalid={!!error} className="min-h-[280px] flex-1" onChange={(e) => onChange({ ...args, text: e.target.value })} />
      </FormField>
      <Switch
        size="sm"
        checked={args.silent === true}
        label={t("edit.tgSilent")}
        description={t("tg.silentHint")}
        onCheckedChange={(v) => {
          // Keep the shape the AI sent: no `silent: false` where the key was absent.
          const next = { ...args };
          if (v) next.silent = true;
          else if ("silent" in args) next.silent = false;
          onChange(next);
        }}
      />
    </>
  );
}

// ---------------------------------------------------------------------------------------------
// Changes (original args -> edited args)
// ---------------------------------------------------------------------------------------------

export function ChangesView({ before, after }: { before: JsonValue; after: JsonValue }) {
  const { t } = useT();
  const keys = changedKeys(before, after);
  if (keys.length === 0) {
    return <p className="py-8 text-center text-base text-fg-subtle">{t("edit.noChangesLong")}</p>;
  }
  if (keys[0] === "*" || !isObject(before) || !isObject(after)) {
    return <DiffView diff={makeUnifiedDiff(prettyJson(before), prettyJson(after), "args.json")} />;
  }
  return (
    <div className="flex flex-col gap-4">
      {keys.map((k) => {
        const a = before[k];
        const b = after[k];
        const long = (typeof a === "string" && (a.includes("\n") || a.length > 80)) || (typeof b === "string" && (b.includes("\n") || b.length > 80));
        return (
          <div key={k}>
            <div className="mb-1.5 font-mono text-sm font-semibold text-fg-muted">{k}</div>
            {long ? (
              <DiffView diff={makeUnifiedDiff(typeof a === "string" ? a : prettyJson(a ?? null), typeof b === "string" ? b : prettyJson(b ?? null), k, 2)} wrap />
            ) : (
              <div className="flex flex-col gap-1 rounded-lg border border-border bg-surface px-3 py-2 font-mono text-sm">
                <span className="break-all text-diff-del-fg line-through decoration-1">{a === undefined ? "—" : typeof a === "string" ? a : JSON.stringify(a)}</span>
                <span className="break-all text-diff-add-fg">{b === undefined ? "—" : typeof b === "string" ? b : JSON.stringify(b)}</span>
              </div>
            )}
          </div>
        );
      })}
    </div>
  );
}
