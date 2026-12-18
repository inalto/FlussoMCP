import { useEffect, useMemo, useState } from "react";
import { RadioGroup } from "radix-ui";
import { ArrowLeft, ArrowRight, Check, KeyRound, ShieldAlert, ShieldCheck, TriangleAlert } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation, useFolders, useMailAccounts, useTelegramChats, useTelegramStatus, useTools } from "@/lib/api/hooks";
import type { ApiKeyScopes, CreatedApiKey, KeyApproval, Selector, TelegramScope } from "@/lib/api/types";
import { formatDate } from "@/lib/format";
import { isConfigured, telegramScopeIncomplete } from "@/lib/telegram";
import { toolMeta } from "@/lib/tools";
import { Button, Checkbox, Dialog, FormField, Input, Select, Switch, Textarea, toast } from "@/components/ui";
import { SelectorField, type SelectorItem } from "./SelectorField";
import { DEFAULT_SCOPES, useScopeSummary } from "./scopes";
import { messages } from "./messages";

type Step = 0 | 1 | 2;
type Expiry = "never" | "7" | "30" | "90" | "365" | "custom";

const NAME_MAX = 60;

function selectorInvalid(sel: Selector): boolean {
  return (sel.mode === "tags" || sel.mode === "only") && sel.ids.length === 0;
}

function localDateInput(date: Date): string {
  const p = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${p(date.getMonth() + 1)}-${p(date.getDate())}`;
}

/** End of the chosen local day, as an RFC 3339 UTC instant. */
function endOfDay(dateInput: string): Date | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateInput);
  if (!m) return null;
  return new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]), 23, 59, 59);
}

export interface KeyWizardProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onCreated: (created: CreatedApiKey) => void;
}

export function KeyWizard({ open, onOpenChange, onCreated }: KeyWizardProps) {
  const { t, language } = useT();
  const lt = useLocalT(messages);
  const summarize = useScopeSummary();

  const [step, setStep] = useState<Step>(0);
  const [name, setName] = useState("");
  const [note, setNote] = useState("");
  const [scopes, setScopes] = useState<ApiKeyScopes>(DEFAULT_SCOPES);
  const [expiry, setExpiry] = useState<Expiry>("never");
  const [customDate, setCustomDate] = useState("");
  const [ackAuto, setAckAuto] = useState(false);
  const [attempted, setAttempted] = useState<Record<number, boolean>>({});

  useEffect(() => {
    if (open) {
      setStep(0);
      setName("");
      setNote("");
      setScopes(DEFAULT_SCOPES);
      setExpiry("never");
      setCustomDate("");
      setAckAuto(false);
      setAttempted({});
    }
  }, [open]);

  const { data: tools } = useTools();
  const { data: accounts } = useMailAccounts();
  const { data: folders } = useFolders();
  const telegram = useTelegramStatus().data;
  const telegramOn = isConfigured(telegram);
  const { data: chats } = useTelegramChats({ enabled: open && telegramOn });

  const toolItems: SelectorItem[] = useMemo(
    () =>
      (tools ?? [])
        .filter((x) => !x.system)
        .map((x) => {
          const meta = toolMeta(x.name);
          const Icon = meta.icon;
          return { id: x.name, label: meta.label ? t(meta.label) : x.title, hint: x.kind === "execute" ? "·  " + lt("scope.canExecute").toLowerCase() : undefined, icon: <Icon className="size-3.5 text-fg-subtle" /> };
        }),
    [tools, t, lt],
  );
  const mailItems: SelectorItem[] = useMemo(() => (accounts ?? []).map((a) => ({ id: a.id, label: a.name, hint: a.email })), [accounts]);
  const folderItems: SelectorItem[] = useMemo(() => (folders ?? []).map((f) => ({ id: f.id, label: f.name, hint: f.provider === "local" ? f.config.path : f.provider })), [folders]);

  const chatItems: SelectorItem[] = useMemo(
    () => (chats ?? []).filter((c) => c.access === "allowed").map((c) => ({ id: c.id, label: c.title, hint: t(`tg.kind.${c.kind}`) })),
    [chats, t],
  );
  const setTelegram = (patch: Partial<TelegramScope>) =>
    setScopes((s) => {
      const telegram = { ...s.telegram, ...patch };
      // Choosing chats for the first time turns on reading, the least risky permission.
      if (patch.chats && s.telegram.chats.mode === "none" && patch.chats.mode !== "none" && !telegram.read && !telegram.send) telegram.read = true;
      return { ...s, telegram };
    });

  const expiresAt: Date | null = useMemo(() => {
    if (expiry === "never") return null;
    if (expiry === "custom") return endOfDay(customDate);
    const d = new Date();
    d.setDate(d.getDate() + Number(expiry));
    return d;
  }, [expiry, customDate]);

  const errors = {
    name: !name.trim() ? lt("wiz.err.name") : name.trim().length > NAME_MAX ? lt("wiz.err.nameLong") : null,
    tools: selectorInvalid(scopes.tools) ? lt("wiz.err.selector") : null,
    mail: selectorInvalid(scopes.mail_accounts) ? lt("wiz.err.selector") : null,
    folders: selectorInvalid(scopes.folders) ? lt("wiz.err.selector") : null,
    telegram: selectorInvalid(scopes.telegram.chats) ? lt("wiz.err.selector") : telegramScopeIncomplete(scopes.telegram) ? lt("wiz.err.telegram") : null,
    date: expiry === "custom" && (!expiresAt || expiresAt.getTime() <= Date.now()) ? lt("wiz.err.date") : null,
    ack: scopes.allow_execute && scopes.approval === "auto_approve" && !ackAuto ? lt("wiz.err.ack") : null,
  };
  const stepOk = [!errors.name, !errors.tools && !errors.mail && !errors.folders && !errors.telegram, !errors.date && !errors.ack] as const;

  const create = useApiMutation("api_key_create", {
    onSuccess: (created) => {
      onCreated(created);
      onOpenChange(false);
    },
    onError: (e) => toast.error(lt("wiz.createFailed"), { description: errorMessage(e) }),
  });

  const next = () => {
    setAttempted((a) => ({ ...a, [step]: true }));
    if (!stepOk[step]) return;
    if (step < 2) setStep((step + 1) as Step);
    else
      create.mutate({
        input: {
          name: name.trim(),
          scopes: {
            ...scopes,
            approval: scopes.allow_execute ? scopes.approval : "inherit",
            telegram: scopes.telegram.chats.mode === "none" ? DEFAULT_SCOPES.telegram : scopes.telegram,
          },
          note: note.trim() || null,
          expires_at: expiresAt ? expiresAt.toISOString() : null,
        },
      });
  };

  const stepLabels = [lt("wiz.step.name"), lt("wiz.step.access"), lt("wiz.step.approval")];
  const summary = summarize({ ...scopes, approval: scopes.allow_execute ? scopes.approval : "inherit" });

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      icon={<KeyRound />}
      title={lt("wiz.title")}
      size="lg"
      dismissOnOutside={false}
      footerStart={
        <ol className="flex items-center gap-2 text-sm" aria-label={lt("wiz.title")}>
          {stepLabels.map((label, i) => (
            <li key={label} className="flex items-center gap-2" aria-current={i === step ? "step" : undefined}>
              <span
                className={cn(
                  "flex size-5 items-center justify-center rounded-full font-display text-2xs font-bold",
                  i < step ? "bg-primary text-primary-fg" : i === step ? "bg-primary-soft text-primary-soft-fg ring-1 ring-primary/50" : "bg-neutral-soft text-neutral-fg",
                )}
              >
                {i < step ? <Check className="size-3" strokeWidth={3} /> : i + 1}
              </span>
              <span className={cn("hidden sm:inline", i === step ? "font-medium text-fg" : "text-fg-subtle")}>{label}</span>
              {i < 2 ? <span className="h-px w-4 bg-border-strong" aria-hidden /> : null}
            </li>
          ))}
        </ol>
      }
      footer={
        <>
          {step > 0 ? (
            <Button variant="ghost" icon={<ArrowLeft />} onClick={() => setStep((step - 1) as Step)}>
              {lt("wiz.back")}
            </Button>
          ) : (
            <Button variant="ghost" onClick={() => onOpenChange(false)}>
              {t("common.cancel")}
            </Button>
          )}
          <Button
            variant={step === 2 && scopes.allow_execute && scopes.approval === "auto_approve" ? "pending" : "primary"}
            loading={create.isPending}
            iconRight={step < 2 ? <ArrowRight /> : undefined}
            icon={step === 2 ? <KeyRound /> : undefined}
            onClick={next}
          >
            {step < 2 ? lt("wiz.next") : lt("wiz.create")}
          </Button>
        </>
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          next();
        }}
      >
        {step === 0 ? (
          <div className="flex flex-col gap-4">
            <FormField label={lt("wiz.name")} htmlFor="key-name" required hint={lt("wiz.nameHint")} error={attempted[0] ? errors.name : null}>
              <Input
                id="key-name"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder={lt("wiz.namePlaceholder")}
                maxLength={NAME_MAX + 20}
                invalid={!!attempted[0] && !!errors.name}
                autoFocus
              />
            </FormField>
            <FormField label={lt("wiz.note")} htmlFor="key-note" hint={lt("wiz.noteHint")}>
              <Textarea id="key-note" value={note} onChange={(e) => setNote(e.target.value)} rows={3} />
            </FormField>
          </div>
        ) : null}

        {step === 1 ? (
          <div className="flex flex-col gap-4">
            <div>
              <h3 className="font-display text-md font-bold text-fg">{lt("wiz.access.title")}</h3>
              <p className="mt-0.5 text-sm text-fg-subtle">{lt("wiz.access.intro")}</p>
            </div>
            <SelectorField
              label={lt("wiz.tools")}
              hint={lt("wiz.toolsHint")}
              value={scopes.tools}
              onChange={(tools) => setScopes((s) => ({ ...s, tools }))}
              items={toolItems}
              allowNone={false}
              error={attempted[1] ? errors.tools : null}
            />
            <SelectorField
              label={lt("wiz.mail")}
              hint={lt("wiz.mailHint")}
              value={scopes.mail_accounts}
              onChange={(mail_accounts) => setScopes((s) => ({ ...s, mail_accounts }))}
              items={mailItems}
              allowNone
              error={attempted[1] ? errors.mail : null}
            />
            <SelectorField
              label={lt("wiz.folders")}
              hint={lt("wiz.foldersHint")}
              value={scopes.folders}
              onChange={(folders) => setScopes((s) => ({ ...s, folders }))}
              items={folderItems}
              allowNone
              error={attempted[1] ? errors.folders : null}
            />
            {telegramOn ? (
              <div className="flex flex-col gap-2.5">
                <SelectorField
                  label={lt("wiz.telegram")}
                  hint={lt("wiz.telegramHint")}
                  value={scopes.telegram.chats}
                  onChange={(chats) => setTelegram({ chats })}
                  items={chatItems}
                  allowNone
                  error={attempted[1] ? errors.telegram : null}
                />
                {scopes.telegram.chats.mode !== "none" ? (
                  <div className="flex flex-col gap-3 rounded-lg border border-border bg-surface-2/50 p-3">
                    {chatItems.length === 0 ? <p className="text-sm text-fg-subtle">{lt("wiz.telegramNoChats")}</p> : null}
                    <Switch size="sm" checked={scopes.telegram.read} onCheckedChange={(read) => setTelegram({ read })} label={lt("wiz.telegramRead")} description={lt("wiz.telegramReadBody")} />
                    <Switch size="sm" checked={scopes.telegram.send} onCheckedChange={(send) => setTelegram({ send })} label={lt("wiz.telegramSend")} description={lt("wiz.telegramSendBody")} />
                    {scopes.telegram.send && !scopes.allow_execute ? (
                      <p role="status" className="rounded-md bg-pending-soft px-2.5 py-1.5 text-sm text-pending-fg">
                        {lt("wiz.telegramSendReadOnly")}
                      </p>
                    ) : null}
                  </div>
                ) : null}
              </div>
            ) : null}
            <RadioGroup.Root
              value={scopes.allow_execute ? "exec" : "read"}
              onValueChange={(v) => setScopes((s) => ({ ...s, allow_execute: v === "exec" }))}
              aria-label={lt("wiz.readOnly")}
              className="grid gap-2.5 sm:grid-cols-2"
            >
              <ChoiceCard value="read" icon={<ShieldCheck />} title={lt("wiz.readOnly")} body={lt("wiz.readOnlyBody")} checked={!scopes.allow_execute} />
              <ChoiceCard value="exec" icon={<ShieldAlert />} title={lt("wiz.canExecute")} body={lt("wiz.canExecuteBody")} checked={scopes.allow_execute} />
            </RadioGroup.Root>
          </div>
        ) : null}

        {step === 2 ? (
          <div className="flex flex-col gap-5">
            <div>
              <h3 className="font-display text-md font-bold text-fg">{lt("wiz.approval.title")}</h3>
              <p className="mt-0.5 text-sm text-fg-subtle">{lt("wiz.approval.intro")}</p>
            </div>
            {scopes.allow_execute ? (
              <>
                <RadioGroup.Root
                  value={scopes.approval}
                  onValueChange={(v) => {
                    setScopes((s) => ({ ...s, approval: v as KeyApproval }));
                    setAckAuto(false);
                  }}
                  aria-label={lt("wiz.approval.title")}
                  className="flex flex-col gap-2"
                >
                  {(["inherit", "always_ask", "auto_approve"] as const).map((v) => (
                    <ChoiceCard
                      key={v}
                      value={v}
                      title={lt(`wiz.approval.${v}` as const)}
                      body={lt(`wiz.approval.${v}Body` as const)}
                      checked={scopes.approval === v}
                      tone={v === "auto_approve" ? "warn" : "normal"}
                      badge={v === "inherit" ? lt("wiz.recommended") : undefined}
                    />
                  ))}
                </RadioGroup.Root>
                {scopes.approval === "auto_approve" ? (
                  <div role="alert" className="flex flex-col gap-3 rounded-lg border border-pending-border bg-pending-soft p-3.5 text-pending-fg">
                    <div className="flex items-start gap-2.5">
                      <TriangleAlert className="mt-0.5 size-4 shrink-0" />
                      <div>
                        <p className="text-base font-medium">{lt("wiz.approval.warnTitle")}</p>
                        <p className="mt-0.5 text-sm">{lt("wiz.approval.warnBody")}</p>
                      </div>
                    </div>
                    <Checkbox checked={ackAuto} onCheckedChange={setAckAuto} label={<span className="font-medium">{lt("wiz.approval.warnAck")}</span>} />
                    {attempted[2] && errors.ack ? <p className="text-sm font-medium">{errors.ack}</p> : null}
                  </div>
                ) : null}
              </>
            ) : (
              <p className="rounded-lg border border-border bg-surface-2 px-3 py-3 text-sm text-fg-muted">{lt("wiz.approval.disabledNote")}</p>
            )}

            <FormField label={lt("wiz.expiry.title")} hint={lt("wiz.expiry.hint")} error={attempted[2] ? errors.date : null}>
              <div className="flex flex-wrap items-center gap-2.5">
                <Select<Expiry>
                  aria-label={lt("wiz.expiry.title")}
                  className="w-44"
                  value={expiry}
                  onValueChange={setExpiry}
                  options={(["never", "7", "30", "90", "365", "custom"] as const).map((v) => ({ value: v, label: lt(`wiz.expiry.${v}` as const) }))}
                />
                {expiry === "custom" ? (
                  <Input
                    type="date"
                    aria-label={lt("wiz.expiry.custom")}
                    value={customDate}
                    min={localDateInput(new Date(Date.now() + 86_400_000))}
                    onChange={(e) => setCustomDate(e.target.value)}
                    invalid={!!attempted[2] && !!errors.date}
                    className="w-44"
                  />
                ) : null}
                {expiresAt && !errors.date ? (
                  <span className="text-sm text-fg-subtle">{lt("wiz.expiry.on", { date: formatDate(expiresAt.toISOString(), language) })}</span>
                ) : null}
              </div>
            </FormField>

            <div className="rounded-lg border border-border bg-surface-2 p-3.5">
              <h4 className="text-sm font-medium text-fg-muted">{lt("wiz.summary")}</h4>
              <p className="mt-1 font-display text-md font-bold text-fg">{name.trim() || lt("wiz.namePlaceholder")}</p>
              <ul className="mt-1.5 flex flex-col gap-0.5 text-sm text-fg-muted">
                {summary.map((s) => (
                  <li key={s.id} className="flex items-center gap-2">
                    <Check className="size-3.5 text-success" />
                    {s.text}
                  </li>
                ))}
              </ul>
            </div>
          </div>
        ) : null}
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}

function ChoiceCard({
  value,
  title,
  body,
  icon,
  checked,
  tone = "normal",
  badge,
}: {
  value: string;
  title: string;
  body: string;
  icon?: React.ReactNode;
  checked: boolean;
  tone?: "normal" | "warn";
  badge?: string;
}) {
  return (
    <RadioGroup.Item
      value={value}
      className={cn(
        "flex items-start gap-3 rounded-lg border bg-surface p-3 text-left transition-colors",
        "hover:border-fg-faint focus-visible:ring-3 focus-visible:ring-primary/25 focus-visible:outline-none",
        checked
          ? tone === "warn"
            ? "border-pending bg-pending-soft/50"
            : "border-primary bg-primary-soft/40"
          : "border-border-strong",
      )}
    >
      <span
        className={cn(
          "mt-0.5 flex size-4 shrink-0 items-center justify-center rounded-full border",
          checked ? (tone === "warn" ? "border-pending bg-pending" : "border-primary bg-primary") : "border-border-strong bg-surface",
        )}
        aria-hidden
      >
        {checked ? <span className="size-1.5 rounded-full bg-white" /> : null}
      </span>
      <span className="min-w-0 flex-1">
        <span className="flex items-center gap-1.5 text-base font-medium text-fg [&_svg]:size-4 [&_svg]:text-fg-muted">
          {icon}
          {title}
          {badge ? <span className="text-xs text-fg-subtle">{badge}</span> : null}
        </span>
        <span className="mt-0.5 block text-sm text-fg-subtle">{body}</span>
      </span>
    </RadioGroup.Item>
  );
}
