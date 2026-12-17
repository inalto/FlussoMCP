import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { AlertTriangle, ArrowLeft, Check, ChevronDown, CircleCheck, CircleX, ExternalLink, Eye, EyeOff, KeyRound, Mail, MinusCircle, PlugZap, Server } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { invoke, errorMessage } from "@/lib/api";
import { useApiMutation, useMailAccounts } from "@/lib/api/hooks";
import { openExternal } from "@/lib/clipboard";
import type { ConnectionTestResult, MailAccount, MailAccountInput, MailSecurity } from "@/lib/api/types";
import { Button, ConfirmDialog, Dialog, FormField, Input, Select, Switch, TagPicker, Textarea, toast } from "@/components/ui";
import { mailMessages } from "./messages";
import { IMAP_PORTS, MAIL_PRESETS, SMTP_PORTS, detectPreset, presetById, type MailPreset, type PresetId } from "./presets";

const EMAIL_RE = /^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/;

interface FormState {
  preset: PresetId;
  name: string;
  email: string;
  displayName: string;
  username: string;
  usernameTouched: boolean;
  password: string;
  imapHost: string;
  imapPort: string;
  imapSec: MailSecurity;
  smtpHost: string;
  smtpPort: string;
  smtpSec: MailSecurity;
  signature: string;
  canSend: boolean;
  enabled: boolean;
  tags: string[];
}

function fromPreset(preset: MailPreset, name: string): FormState {
  return {
    preset: preset.id,
    name,
    email: "",
    displayName: "",
    username: "",
    usernameTouched: false,
    password: "",
    imapHost: preset.imap_host,
    imapPort: String(preset.imap_port),
    imapSec: preset.imap_security,
    smtpHost: preset.smtp_host,
    smtpPort: String(preset.smtp_port),
    smtpSec: preset.smtp_security,
    signature: "",
    canSend: true,
    enabled: true,
    tags: [],
  };
}

function fromAccount(a: MailAccount): FormState {
  return {
    preset: detectPreset(a.imap_host),
    name: a.name,
    email: a.email,
    displayName: a.display_name ?? "",
    username: a.username,
    usernameTouched: a.username !== a.email,
    password: "",
    imapHost: a.imap_host,
    imapPort: String(a.imap_port),
    imapSec: a.imap_security,
    smtpHost: a.smtp_host,
    smtpPort: String(a.smtp_port),
    smtpSec: a.smtp_security,
    signature: a.signature ?? "",
    canSend: a.can_send,
    enabled: a.enabled,
    tags: a.tag_ids,
  };
}

function toInput(f: FormState): MailAccountInput {
  const email = f.email.trim();
  return {
    name: f.name.trim(),
    email,
    display_name: f.displayName.trim() || null,
    username: f.username.trim() || email,
    imap_host: f.imapHost.trim().toLowerCase(),
    imap_port: Number(f.imapPort),
    imap_security: f.imapSec,
    smtp_host: f.smtpHost.trim().toLowerCase(),
    smtp_port: Number(f.smtpPort),
    smtp_security: f.smtpSec,
    signature: f.signature.trim() ? f.signature : null,
    can_send: f.canSend,
    enabled: f.enabled,
    tag_ids: f.tags,
  };
}

const validPort = (v: string) => /^\d{1,5}$/.test(v.trim()) && Number(v) >= 1 && Number(v) <= 65535;
const validHost = (v: string) => /^[^\s/:]+$/.test(v.trim());
const shortName = (p: MailPreset) => p.label.split(/[\s/]/)[0];

type FieldKey = "name" | "email" | "username" | "password" | "imapHost" | "imapPort" | "smtpHost" | "smtpPort";
type Errors = Partial<Record<FieldKey, string>>;

export interface AccountDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Account being edited; null = new account. */
  account: MailAccount | null;
  /** Provider chosen from the empty state (skips the picker). */
  initialPreset?: PresetId | null;
  onSaved: (account: MailAccount, info: { isNew: boolean; tested: boolean }) => void;
}

/** Guided add/edit dialog for an email account. */
export function AccountDialog({ open, onOpenChange, account, initialPreset, onSaved }: AccountDialogProps) {
  const lt = useLocalT(mailMessages);
  const { t } = useT();
  const { data: accounts = [] } = useMailAccounts();
  const create = useApiMutation("mail_account_create");
  const update = useApiMutation("mail_account_update");

  const [step, setStep] = useState<"provider" | "form">("form");
  const [form, setForm] = useState<FormState>(() => fromPreset(presetById("generic"), ""));
  const [initial, setInitial] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const [touched, setTouched] = useState<Set<FieldKey>>(new Set());
  const [showPass, setShowPass] = useState(false);
  const [serverOpen, setServerOpen] = useState(false);
  const [discardOpen, setDiscardOpen] = useState(false);
  const [test, setTest] = useState<TestState>({ status: "idle" });
  const testSeq = useRef(0);

  const isEdit = !!account;

  const uniqueName = useCallback(
    (base: string) => {
      const taken = new Set(accounts.map((a) => a.name.toLowerCase()));
      if (!base || !taken.has(base.toLowerCase())) return base;
      let n = 2;
      while (taken.has(`${base} ${n}`.toLowerCase())) n += 1;
      return `${base} ${n}`;
    },
    [accounts],
  );

  // Reset every time the dialog opens.
  useEffect(() => {
    if (!open) return;
    testSeq.current += 1;
    let next: FormState;
    if (account) {
      next = fromAccount(account);
      setStep("form");
    } else if (initialPreset) {
      const p = presetById(initialPreset);
      next = fromPreset(p, p.id === "generic" ? "" : uniqueName(shortName(p)));
      setStep("form");
    } else {
      next = fromPreset(presetById("generic"), "");
      setStep("provider");
    }
    setForm(next);
    setInitial(JSON.stringify(next));
    setSubmitted(false);
    setTouched(new Set());
    setShowPass(false);
    setServerOpen(next.preset === "generic" && !account);
    setTest({ status: "idle" });
    setDiscardOpen(false);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const preset = presetById(form.preset);
  const dirty = JSON.stringify(form) !== initial;

  const set = <K extends keyof FormState>(key: K, value: FormState[K]) => setForm((f) => ({ ...f, [key]: value }));
  const touch = (key: FieldKey) => setTouched((s) => (s.has(key) ? s : new Set(s).add(key)));

  const choosePreset = (id: PresetId) => {
    const p = presetById(id);
    const base = fromPreset(p, p.id === "generic" ? "" : uniqueName(shortName(p)));
    setForm({
      ...base,
      email: form.email,
      displayName: form.displayName,
      tags: form.tags,
      username: form.usernameTouched ? form.username : form.email,
      usernameTouched: form.usernameTouched,
    });
    setServerOpen(id === "generic");
    setTest({ status: "idle" });
    setStep("form");
  };

  const setEmail = (email: string) => setForm((f) => ({ ...f, email, username: f.usernameTouched ? f.username : email.trim() }));

  const setSecurity = (kind: "imap" | "smtp", sec: MailSecurity) =>
    setForm((f) => {
      if (kind === "imap") {
        const wasDefault = f.imapPort === String(IMAP_PORTS[f.imapSec]);
        return { ...f, imapSec: sec, imapPort: wasDefault ? String(IMAP_PORTS[sec]) : f.imapPort };
      }
      const wasDefault = f.smtpPort === String(SMTP_PORTS[f.smtpSec]);
      return { ...f, smtpSec: sec, smtpPort: wasDefault ? String(SMTP_PORTS[sec]) : f.smtpPort };
    });

  const errors: Errors = useMemo(() => {
    const e: Errors = {};
    const name = form.name.trim();
    if (!name) e.name = lt("v.name");
    else if (accounts.some((a) => a.id !== account?.id && a.name.toLowerCase() === name.toLowerCase())) e.name = lt("v.nameDup");
    if (!EMAIL_RE.test(form.email.trim())) e.email = lt("v.email");
    if (!(form.username.trim() || form.email.trim())) e.username = lt("v.username");
    if (!isEdit && !form.password) e.password = lt("v.password");
    if (!form.imapHost.trim()) e.imapHost = lt("v.host");
    else if (!validHost(form.imapHost)) e.imapHost = lt("v.hostBad");
    if (!validPort(form.imapPort)) e.imapPort = lt("v.port");
    if (!form.smtpHost.trim()) e.smtpHost = lt("v.host");
    else if (!validHost(form.smtpHost)) e.smtpHost = lt("v.hostBad");
    if (!validPort(form.smtpPort)) e.smtpPort = lt("v.port");
    return e;
  }, [accounts, account?.id, form, isEdit, lt]);

  const err = (key: FieldKey) => (submitted || touched.has(key) ? errors[key] : undefined);
  const serverHasError = !!(errors.imapHost || errors.imapPort || errors.smtpHost || errors.smtpPort);

  // ---------------------------------------------------------------- connection test
  const testKey = JSON.stringify([form.email, form.username, form.password, form.imapHost, form.imapPort, form.imapSec, form.smtpHost, form.smtpPort, form.smtpSec]);
  const hostsOk = !errors.email && !errors.imapHost && !errors.imapPort && !errors.smtpHost && !errors.smtpPort;
  const canTest = hostsOk && (!!form.password || (isEdit && !!account?.secret_ref));
  const testHint = !canTest ? (hostsOk ? lt("test.needPassword") : lt("test.needHosts")) : null;

  const runTest = async () => {
    const seq = ++testSeq.current;
    setTest({ status: "running" });
    try {
      const result = await invoke("mail_account_test_settings", {
        input: toInput(form),
        password: form.password || null,
        account_id: account?.id ?? null,
      });
      if (seq === testSeq.current) setTest({ status: "done", result, key: testKey });
    } catch (e) {
      if (seq === testSeq.current) setTest({ status: "error", message: errorMessage(e), key: testKey });
    }
  };

  // ---------------------------------------------------------------- save
  const saving = create.isPending || update.isPending;

  const save = () => {
    setSubmitted(true);
    if (Object.keys(errors).length > 0) {
      if (serverHasError) setServerOpen(true);
      requestAnimationFrame(() => document.querySelector<HTMLElement>("#mail-form [aria-invalid=true]")?.focus());
      return;
    }
    const input = toInput(form);
    const tested = test.status === "done" && test.key === testKey && test.result.ok;
    const done = (saved: MailAccount) => {
      onSaved(saved, { isNew: !isEdit, tested });
      onOpenChange(false);
    };
    const fail = (e: unknown) => toast.error(lt("save.failed"), { description: errorMessage(e) });
    if (account) update.mutate({ id: account.id, input, password: form.password || null }, { onSuccess: done, onError: fail });
    else create.mutate({ input, password: form.password || null }, { onSuccess: done, onError: fail });
  };

  const requestClose = () => {
    if (saving) return;
    if (dirty && step === "form") setDiscardOpen(true);
    else onOpenChange(false);
  };

  const title = account ? lt("dlg.editTitle", { name: account.name }) : step === "provider" ? lt("dlg.pickTitle") : lt("dlg.addTitle");
  const description = !account && step === "provider" ? lt("dlg.pickBody") : undefined;
  const stale = (test.status === "done" || test.status === "error") && test.key !== testKey;

  return (
    <>
      <Dialog
        open={open}
        onOpenChange={(o) => (o ? onOpenChange(true) : requestClose())}
        size="lg"
        icon={<Mail />}
        title={title}
        description={description}
        dismissOnOutside={step === "provider"}
        footer={
          step === "form" ? (
            <>
              <Button variant="secondary" onClick={requestClose} disabled={saving}>
                {t("common.cancel")}
              </Button>
              <Button variant="primary" type="submit" form="mail-form" loading={saving} icon={<Check />}>
                {isEdit ? lt("save.update") : lt("save.add")}
              </Button>
            </>
          ) : (
            <Button variant="secondary" onClick={requestClose}>
              {t("common.cancel")}
            </Button>
          )
        }
        footerStart={
          step === "form" && !isEdit ? (
            <button type="button" onClick={() => setStep("provider")} className="inline-flex items-center gap-1 rounded text-fg-muted hover:text-fg">
              <ArrowLeft className="size-3.5" />
              {lt("dlg.changeProvider")}
            </button>
          ) : null
        }
      >
        {step === "provider" ? (
          <ProviderGrid onPick={choosePreset} />
        ) : (
          <form
            id="mail-form"
            noValidate
            className="flex flex-col gap-5"
            onSubmit={(e) => {
              e.preventDefault();
              save();
            }}
          >
            <div className="flex items-center gap-3 rounded-lg border border-border bg-surface-2 px-3 py-2.5">
              <ProviderMark preset={preset} />
              <div className="min-w-0 flex-1">
                <p className="text-sm text-fg-subtle">{lt("dlg.provider")}</p>
                <p className="truncate text-base font-medium text-fg">{preset.label}</p>
              </div>
            </div>

            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <FormField label={lt("f.email")} htmlFor="mail-email" error={err("email")} required>
                <Input
                  id="mail-email"
                  type="email"
                  autoFocus={!isEdit}
                  autoComplete="off"
                  spellCheck={false}
                  value={form.email}
                  invalid={!!err("email")}
                  placeholder={lt("f.email.placeholder")}
                  onChange={(e) => setEmail(e.target.value)}
                  onBlur={() => touch("email")}
                />
              </FormField>
              <FormField label={lt("f.name")} htmlFor="mail-name" hint={lt("f.name.hint")} error={err("name")} required>
                <Input
                  id="mail-name"
                  value={form.name}
                  invalid={!!err("name")}
                  placeholder={lt("f.name.placeholder")}
                  onChange={(e) => set("name", e.target.value)}
                  onBlur={() => touch("name")}
                />
              </FormField>
              <FormField
                label={preset.appPassword ? lt("f.password.app") : lt("f.password")}
                htmlFor="mail-password"
                error={err("password")}
                hint={isEdit && account?.secret_ref ? lt("f.password.keep") : undefined}
                required={!isEdit}
              >
                <Input
                  id="mail-password"
                  type={showPass ? "text" : "password"}
                  autoComplete="new-password"
                  spellCheck={false}
                  value={form.password}
                  invalid={!!err("password")}
                  placeholder={isEdit && account?.secret_ref ? "••••••••" : undefined}
                  onChange={(e) => set("password", e.target.value)}
                  onBlur={() => touch("password")}
                  trailing={
                    <button
                      type="button"
                      onClick={() => setShowPass((s) => !s)}
                      aria-label={showPass ? lt("f.password.hide") : lt("f.password.show")}
                      aria-pressed={showPass}
                      className="flex size-6 items-center justify-center rounded text-fg-subtle hover:bg-surface-hover hover:text-fg"
                    >
                      {showPass ? <EyeOff className="size-3.5" /> : <Eye className="size-3.5" />}
                    </button>
                  }
                />
              </FormField>
              <FormField label={lt("f.display")} htmlFor="mail-display" hint={lt("f.display.hint")}>
                <Input id="mail-display" value={form.displayName} placeholder={lt("f.display.placeholder")} onChange={(e) => set("displayName", e.target.value)} />
              </FormField>
            </div>

            <AppPasswordHint preset={preset} />

            <ServerSection
              form={form}
              open={serverOpen}
              onToggle={() => setServerOpen((o) => !o)}
              err={err}
              touch={touch}
              set={set}
              setSecurity={setSecurity}
              onUsername={(v) => setForm((f) => ({ ...f, username: v, usernameTouched: true }))}
            />

            <TestPanel state={test} stale={stale} canSend={form.canSend} disabledHint={testHint} onRun={() => void runTest()} />

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <Switch checked={form.canSend} onCheckedChange={(v) => set("canSend", v)} label={lt("f.canSend")} description={lt("f.canSend.hint")} />
              <Switch checked={form.enabled} onCheckedChange={(v) => set("enabled", v)} label={lt("f.enabled")} description={lt("f.enabled.hint")} />
            </div>

            <FormField label={lt("f.tags")} hint={lt("f.tags.hint")}>
              <TagPicker value={form.tags} onChange={(ids) => set("tags", ids)} />
            </FormField>

            <FormField label={lt("f.signature")} htmlFor="mail-signature" hint={lt("f.signature.hint")}>
              <Textarea id="mail-signature" rows={3} value={form.signature} onChange={(e) => set("signature", e.target.value)} />
            </FormField>
          </form>
        )}
      </Dialog>

      <ConfirmDialog
        open={discardOpen}
        onOpenChange={setDiscardOpen}
        title={lt("discard.title")}
        description={lt("discard.body")}
        confirmLabel={lt("discard.confirm")}
        onConfirm={() => {
          setDiscardOpen(false);
          onOpenChange(false);
        }}
      />
    </>
  );
}

// -------------------------------------------------------------------------------------------
// Provider picker
// -------------------------------------------------------------------------------------------

export function ProviderMark({ preset, size = "md" }: { preset: MailPreset; size?: "md" | "lg" }) {
  return (
    <span
      aria-hidden
      className={cn("flex shrink-0 items-center justify-center rounded-lg font-display font-bold", size === "lg" ? "size-10 text-lg" : "size-8 text-md")}
      style={{
        color: preset.color,
        backgroundColor: `color-mix(in srgb, ${preset.color} 14%, transparent)`,
        boxShadow: `inset 0 0 0 1px color-mix(in srgb, ${preset.color} 30%, transparent)`,
      }}
    >
      {preset.mark}
    </span>
  );
}

export function ProviderGrid({ onPick, columns = 3 }: { onPick: (id: PresetId) => void; columns?: 3 | 4 }) {
  const lt = useLocalT(mailMessages);
  return (
    <div className={cn("grid grid-cols-2 gap-2.5", columns === 4 ? "sm:grid-cols-4" : "sm:grid-cols-3")}>
      {MAIL_PRESETS.map((p) => (
        <button
          key={p.id}
          type="button"
          onClick={() => onPick(p.id)}
          className="flex items-center gap-3 rounded-lg border border-border bg-surface px-3 py-3 text-left shadow-xs transition-[border-color,background-color,box-shadow] hover:border-primary/50 hover:bg-surface-hover focus-visible:border-primary"
        >
          <ProviderMark preset={p} size="lg" />
          <span className="min-w-0 flex-1">
            <span className="block truncate text-base font-medium text-fg">{p.id === "generic" ? lt("emptyOther") : p.label}</span>
            {p.id !== "generic" ? <span className="block truncate font-mono text-xs text-fg-subtle">{p.imap_host}</span> : null}
          </span>
        </button>
      ))}
    </div>
  );
}

// -------------------------------------------------------------------------------------------
// App password hint
// -------------------------------------------------------------------------------------------

function AppPasswordHint({ preset }: { preset: MailPreset }) {
  const lt = useLocalT(mailMessages);
  if (preset.id === "generic") {
    return (
      <p className="-mt-2 flex items-start gap-2 text-sm text-fg-subtle">
        <KeyRound className="mt-0.5 size-3.5 shrink-0" />
        {lt("app.other")}
      </p>
    );
  }
  if (!preset.appPassword) return null;
  return (
    <div className="flex items-start gap-3 rounded-lg border border-info-border bg-info-soft px-3.5 py-3 text-info-fg">
      <KeyRound className="mt-0.5 size-4 shrink-0" />
      <div className="min-w-0 flex-1">
        <p className="text-base font-medium">{lt("app.title")}</p>
        <p className="mt-0.5 text-sm opacity-90">{lt("app.body", { provider: preset.label })}</p>
        {preset.appPasswordUrl ? (
          <button
            type="button"
            onClick={() => void openExternal(preset.appPasswordUrl as string)}
            className="mt-1.5 inline-flex items-center gap-1 rounded text-sm font-medium underline underline-offset-2 hover:opacity-80"
          >
            {lt("app.open")}
            <ExternalLink className="size-3" />
          </button>
        ) : null}
      </div>
    </div>
  );
}

// -------------------------------------------------------------------------------------------
// Server section
// -------------------------------------------------------------------------------------------

interface ServerSectionProps {
  form: FormState;
  open: boolean;
  onToggle: () => void;
  err: (k: FieldKey) => string | undefined;
  touch: (k: FieldKey) => void;
  set: <K extends keyof FormState>(key: K, value: FormState[K]) => void;
  setSecurity: (kind: "imap" | "smtp", sec: MailSecurity) => void;
  onUsername: (v: string) => void;
}

function ServerSection({ form, open, onToggle, err, touch, set, setSecurity, onUsername }: ServerSectionProps) {
  const lt = useLocalT(mailMessages);
  const secOptions = [
    { value: "tls" as const, label: lt("f.sec.tls") },
    { value: "starttls" as const, label: lt("f.sec.starttls") },
    { value: "none" as const, label: lt("f.sec.none") },
  ];
  return (
    <div className="rounded-lg border border-border">
      <button
        type="button"
        onClick={onToggle}
        aria-expanded={open}
        aria-controls="mail-server-fields"
        className="flex w-full items-center gap-3 rounded-lg px-3.5 py-2.5 text-left hover:bg-surface-hover"
      >
        <Server className="size-4 shrink-0 text-fg-muted" />
        <span className="min-w-0 flex-1">
          <span className="block text-base font-medium text-fg">{lt("f.server")}</span>
          {!open ? (
            <span className="block truncate font-mono text-xs text-fg-subtle">
              IMAP {form.imapHost || "—"}:{form.imapPort} · SMTP {form.smtpHost || "—"}:{form.smtpPort}
            </span>
          ) : null}
        </span>
        <span className="text-sm text-fg-subtle">{open ? lt("f.server.hide") : lt("f.server.show")}</span>
        <ChevronDown className={cn("size-4 text-fg-subtle transition-transform", open && "rotate-180")} />
      </button>
      {open ? (
        <div id="mail-server-fields" className="flex flex-col gap-4 border-t border-border px-3.5 py-4">
          <FormField label={lt("f.username")} htmlFor="mail-username" hint={lt("f.username.hint")} error={err("username")}>
            <Input id="mail-username" value={form.username} invalid={!!err("username")} autoComplete="off" spellCheck={false} onChange={(e) => onUsername(e.target.value)} />
          </FormField>
          <div className="grid grid-cols-[1fr_88px_150px] gap-3">
            <FormField label={lt("f.imapHost")} htmlFor="mail-imap-host" error={err("imapHost")}>
              <Input id="mail-imap-host" mono value={form.imapHost} invalid={!!err("imapHost")} placeholder={lt("f.host.placeholder")} spellCheck={false} onChange={(e) => set("imapHost", e.target.value)} onBlur={() => touch("imapHost")} />
            </FormField>
            <FormField label={lt("f.port")} htmlFor="mail-imap-port" error={err("imapPort")}>
              <Input id="mail-imap-port" mono inputMode="numeric" value={form.imapPort} invalid={!!err("imapPort")} onChange={(e) => set("imapPort", e.target.value)} onBlur={() => touch("imapPort")} />
            </FormField>
            <FormField label={lt("f.security")} htmlFor="mail-imap-sec">
              <Select id="mail-imap-sec" value={form.imapSec} onValueChange={(v) => setSecurity("imap", v)} options={secOptions} />
            </FormField>
            <FormField label={lt("f.smtpHost")} htmlFor="mail-smtp-host" error={err("smtpHost")}>
              <Input id="mail-smtp-host" mono value={form.smtpHost} invalid={!!err("smtpHost")} placeholder={lt("f.host.placeholder")} spellCheck={false} onChange={(e) => set("smtpHost", e.target.value)} onBlur={() => touch("smtpHost")} />
            </FormField>
            <FormField label={lt("f.port")} htmlFor="mail-smtp-port" error={err("smtpPort")}>
              <Input id="mail-smtp-port" mono inputMode="numeric" value={form.smtpPort} invalid={!!err("smtpPort")} onChange={(e) => set("smtpPort", e.target.value)} onBlur={() => touch("smtpPort")} />
            </FormField>
            <FormField label={lt("f.security")} htmlFor="mail-smtp-sec">
              <Select id="mail-smtp-sec" value={form.smtpSec} onValueChange={(v) => setSecurity("smtp", v)} options={secOptions} />
            </FormField>
          </div>
          {form.imapSec === "none" || form.smtpSec === "none" ? (
            <p className="flex items-start gap-2 rounded-md bg-pending-soft px-3 py-2 text-sm text-pending-fg">
              <AlertTriangle className="mt-0.5 size-3.5 shrink-0" />
              {lt("f.sec.noneWarn")}
            </p>
          ) : null}
        </div>
      ) : null}
    </div>
  );
}

// -------------------------------------------------------------------------------------------
// Connection test panel
// -------------------------------------------------------------------------------------------

type TestState =
  | { status: "idle" }
  | { status: "running" }
  | { status: "done"; result: ConnectionTestResult; key: string }
  | { status: "error"; message: string; key: string };

interface Line {
  state: "ok" | "fail" | "skipped";
  text: string;
}

/** Splits a combined test result into a line for IMAP and one for SMTP. */
export function splitResult(r: ConnectionTestResult, canSend: boolean): { imap: Line; smtp: Line } {
  const find = (re: RegExp) => r.details.find((d) => re.test(d));
  const imapDetail = find(/^imap/i);
  const smtpDetail = find(/^smtp/i);
  if (r.ok) {
    return {
      imap: { state: "ok", text: imapDetail ?? r.message },
      smtp: canSend ? { state: "ok", text: smtpDetail ?? r.message } : { state: "skipped", text: "" },
    };
  }
  const msg = r.message;
  if (/smtp/i.test(msg) && !/imap/i.test(msg)) {
    return { imap: { state: imapDetail ? "ok" : "skipped", text: imapDetail ?? "" }, smtp: { state: "fail", text: msg } };
  }
  return { imap: { state: "fail", text: msg }, smtp: { state: "skipped", text: "" } };
}

interface TestPanelProps {
  state: TestState;
  stale: boolean;
  canSend: boolean;
  disabledHint: string | null;
  onRun: () => void;
}

function TestPanel({ state, stale, canSend, disabledHint, onRun }: TestPanelProps) {
  const lt = useLocalT(mailMessages);
  const running = state.status === "running";
  const lines = state.status === "done" ? splitResult(state.result, canSend) : null;
  return (
    <div className="rounded-lg border border-border bg-surface-2 p-3.5" aria-live="polite">
      <div className="flex items-center gap-3">
        <PlugZap className="size-4 shrink-0 text-fg-muted" />
        <div className="min-w-0 flex-1">
          <p className="text-base font-medium text-fg">{lt("test.title")}</p>
          <p className="text-sm text-fg-subtle">{running ? lt("test.running") : (disabledHint ?? lt("test.idle"))}</p>
        </div>
        <Button variant="secondary" onClick={onRun} loading={running} disabled={!!disabledHint} icon={<PlugZap />}>
          {state.status === "idle" || running ? lt("test.run") : lt("test.rerun")}
        </Button>
      </div>

      {state.status === "error" ? (
        <p role="alert" className="selectable mt-3 flex items-start gap-2 rounded-md bg-danger-soft px-3 py-2 text-sm text-danger-fg">
          <CircleX className="mt-0.5 size-4 shrink-0" />
          <span className="min-w-0 break-words">{state.message}</span>
        </p>
      ) : null}

      {lines && state.status === "done" ? (
        <div className="mt-3 flex flex-col gap-2">
          <TestRow label={lt("test.imap")} line={lines.imap} latency={state.result.ok ? state.result.latency_ms : null} />
          <TestRow label={lt("test.smtp")} line={lines.smtp} skippedText={canSend ? lt("test.skipped") : lt("test.noSend")} />
          {state.result.ok
            ? state.result.details
                .filter((d) => !/^(imap|smtp)/i.test(d))
                .map((d) => (
                  <p key={d} className="pl-7 text-sm text-fg-subtle">
                    {d}
                  </p>
                ))
            : null}
        </div>
      ) : null}
      {stale ? <p className="mt-3 text-sm text-pending-fg">{lt("test.stale")}</p> : null}
    </div>
  );
}

function TestRow({ label, line, latency, skippedText }: { label: string; line: Line; latency?: number | null; skippedText?: string }) {
  const lt = useLocalT(mailMessages);
  const icon: ReactNode =
    line.state === "ok" ? <CircleCheck className="size-4 text-success" /> : line.state === "fail" ? <CircleX className="size-4 text-danger" /> : <MinusCircle className="size-4 text-fg-faint" />;
  return (
    <div className="flex items-start gap-2.5 rounded-md bg-surface px-3 py-2 shadow-xs">
      <span className="mt-0.5 shrink-0">{icon}</span>
      <div className="min-w-0 flex-1">
        <p className="text-sm font-medium text-fg">
          {label}
          <span className={cn("ml-2 font-normal", line.state === "ok" ? "text-success-fg" : line.state === "fail" ? "text-danger-fg" : "text-fg-subtle")}>
            {line.state === "ok" ? lt("test.ok") : line.state === "fail" ? lt("test.fail") : (skippedText ?? lt("test.skipped"))}
          </span>
        </p>
        {line.text ? <p className="selectable mt-0.5 font-mono text-xs break-words text-fg-subtle">{line.text}</p> : null}
      </div>
      {latency ? <span className="shrink-0 font-display text-xs text-fg-subtle tabular">{lt("test.latency", { ms: latency })}</span> : null}
    </div>
  );
}
