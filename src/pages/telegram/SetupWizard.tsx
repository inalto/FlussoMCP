import { useEffect, useId, useRef, useState } from "react";
import { ArrowLeft, ArrowRight, Check, CheckCircle2, ExternalLink, Eye, EyeOff, Lightbulb, Lock, Send, ShieldCheck, UserPlus } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { errorMessage, invoke } from "@/lib/api";
import { useApiMutation } from "@/lib/api/hooks";
import type { TelegramApprover, TelegramStatus } from "@/lib/api/types";
import { openExternal } from "@/lib/clipboard";
import { isConfigured, tokenProblem } from "@/lib/telegram";
import { Button, Dialog, FormField, IconButton, Input } from "@/components/ui";
import { LinkPanel } from "./LinkPanel";
import { BotIdentity, HowToStep, useTelegramT } from "./parts";

/** `setup` = the three guided steps; `token` = only the token (replace it); `link` = only step 3. */
export type WizardMode = "setup" | "token" | "link";
type Step = 0 | 1 | 2;

const BOTFATHER_URL = "https://t.me/BotFather";

export interface SetupWizardProps {
  mode: WizardMode | null;
  onClose: () => void;
  status: TelegramStatus;
}

export function SetupWizard({ mode, onClose, status }: SetupWizardProps) {
  // Mounted only while open: every opening starts from a clean state (no token left around).
  return mode ? <WizardDialog key={mode} mode={mode} onClose={onClose} status={status} /> : null;
}

function WizardDialog({ mode, onClose, status }: { mode: WizardMode; onClose: () => void; status: TelegramStatus }) {
  const { t } = useT();
  const { lt } = useTelegramT();
  const configuredAtOpen = useState(() => isConfigured(status))[0];
  const [step, setStep] = useState<Step>(mode === "link" ? 2 : mode === "token" ? 1 : configuredAtOpen ? 2 : 0);
  const [saved, setSaved] = useState(false);
  const [linked, setLinked] = useState<TelegramApprover | null>(null);
  const [busy, setBusy] = useState(false);

  const close = () => {
    // A code nobody used must not stay valid behind a closed dialog.
    if (status.link || status.link_failure) void invoke("telegram_link_cancel", {}).catch(() => undefined);
    onClose();
  };

  const tokenDone = saved || (mode === "setup" && configuredAtOpen);
  const stepLabels = [lt("wiz.step.create"), lt("wiz.step.token"), lt("wiz.step.link")];
  const formId = useId();

  // Focus follows the flow for keyboard users. When a step ends, the control that had the focus
  // disappears and the dialog takes it back for itself: move it to the next thing to press.
  const nextRef = useRef<HTMLButtonElement>(null);
  const linkedId = linked?.id ?? null;
  useEffect(() => {
    if (!saved && !linkedId) return;
    const timer = window.setTimeout(() => nextRef.current?.focus(), 60);
    return () => window.clearTimeout(timer);
  }, [saved, linkedId]);

  // A step reached from another one: the button that was pressed is gone and the dialog took
  // the focus back for itself. Land on the first thing to use in the new step: the token field,
  // the button of the link panel (which takes over when the code arrives a moment later).
  const bodyRef = useRef<HTMLDivElement>(null);
  const openedAt = useRef<number>(step);
  useEffect(() => {
    if (step === openedAt.current) return;
    openedAt.current = -1;
    const timer = window.setTimeout(() => bodyRef.current?.querySelector<HTMLElement>("[data-autofocus]:not(:disabled), input:not([type=hidden])")?.focus(), 60);
    return () => window.clearTimeout(timer);
  }, [step]);

  const footer =
    mode === "link" || step === 2 ? (
      linked ? (
        <Button ref={nextRef} variant="primary" onClick={close}>
          {lt("wiz.done")}
        </Button>
      ) : (
        <Button variant="ghost" onClick={close}>
          {mode === "link" ? t("common.close") : lt("wiz.skipLink")}
        </Button>
      )
    ) : step === 0 ? (
      <>
        <Button variant="ghost" onClick={close}>
          {t("common.cancel")}
        </Button>
        {/* The dialog opens with the focus here, not on the X that closes it. */}
        <Button data-autofocus variant="primary" iconRight={<ArrowRight />} onClick={() => setStep(1)}>
          {lt("wiz.next")}
        </Button>
      </>
    ) : (
      <>
        {mode === "setup" && !tokenDone ? (
          <Button variant="ghost" icon={<ArrowLeft />} onClick={() => setStep(0)}>
            {lt("wiz.back")}
          </Button>
        ) : mode === "token" && !saved ? (
          <Button variant="ghost" onClick={close}>
            {t("common.cancel")}
          </Button>
        ) : null}
        {tokenDone ? (
          mode === "token" ? (
            <Button ref={nextRef} variant="primary" onClick={close}>
              {lt("wiz.done")}
            </Button>
          ) : (
            <Button ref={nextRef} variant="primary" iconRight={<ArrowRight />} onClick={() => setStep(2)}>
              {lt("wiz.next")}
            </Button>
          )
        ) : (
          // The button lives in the footer but submits the form of the step.
          <Button variant="primary" type="submit" form={formId} loading={busy} icon={<ShieldCheck />}>
            {busy ? lt("wiz.token.verifying") : lt("wiz.token.verify")}
          </Button>
        )}
      </>
    );

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && close()}
      icon={mode === "link" ? <UserPlus /> : <Send />}
      title={mode === "link" ? lt("link.title") : mode === "token" ? lt("wiz.titleToken") : lt("wiz.title")}
      description={mode === "link" ? lt("link.lead") : undefined}
      size={mode === "token" ? "md" : "lg"}
      dismissOnOutside={false}
      footerStart={
        mode === "setup" ? (
          <ol className="flex items-center gap-2 text-sm" aria-label={lt("wiz.title")}>
            {stepLabels.map((label, i) => (
              <li key={label} className="flex items-center gap-2" aria-current={i === step ? "step" : undefined}>
                <span
                  className={cn(
                    "flex size-5 items-center justify-center rounded-full font-display text-2xs font-bold",
                    i < step ? "bg-primary text-primary-fg" : i === step ? "bg-primary-soft text-primary-soft-fg ring-1 ring-primary/50" : "bg-neutral-soft text-neutral-fg",
                  )}
                >
                  {i < step ? <Check className="size-3" strokeWidth={3} aria-hidden /> : i + 1}
                </span>
                {/* The names show from 640px (the window is never narrower than that with room
                    for them); below, they are still there for screen readers. */}
                <span className={cn("sr-only sm:not-sr-only", i === step ? "font-medium text-fg" : "text-fg-subtle")}>{label}</span>
                {i < step ? <span className="sr-only">({lt("wiz.stepDone")})</span> : null}
                {i < 2 ? <span className="h-px w-4 bg-border-strong" aria-hidden /> : null}
              </li>
            ))}
          </ol>
        ) : undefined
      }
      footer={footer}
    >
      <div ref={bodyRef}>
        {step === 0 ? <CreateStep onHaveToken={() => setStep(1)} /> : null}
        {step === 1 ? <TokenStep formId={formId} mode={mode} status={status} done={tokenDone} onBusy={setBusy} onSaved={() => setSaved(true)} /> : null}
        {step === 2 ? (
          <div className="flex flex-col gap-4">
            {mode === "setup" ? <p className="text-base text-fg-muted">{lt("wiz.link.lead")}</p> : null}
            <LinkPanel status={status} autoStart onLinkedChange={setLinked} />
          </div>
        ) : null}
      </div>
    </Dialog>
  );
}

function CreateStep({ onHaveToken }: { onHaveToken: () => void }) {
  const { lt } = useTelegramT();
  return (
    <div className="flex flex-col gap-4">
      <p className="text-base text-fg-muted">{lt("wiz.create.lead")}</p>
      <ol className="flex flex-col gap-3.5">
        <HowToStep n={1} title={lt("wiz.create.s1")}>
          {lt("wiz.create.s1d")}
        </HowToStep>
        <HowToStep n={2} title={lt("wiz.create.s2")}>
          {lt("wiz.create.s2d")}
        </HowToStep>
        <HowToStep n={3} title={lt("wiz.create.s3")}>
          {lt("wiz.create.s3d")}
        </HowToStep>
      </ol>
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <Button icon={<ExternalLink />} onClick={() => void openExternal(BOTFATHER_URL)}>
          {lt("wiz.create.open")}
        </Button>
        {/* Who already made the bot skips the instructions. */}
        <Button variant="link" onClick={onHaveToken}>
          {lt("wiz.haveToken")}
        </Button>
      </div>
      <div className="flex gap-2.5 rounded-lg border border-border bg-surface-2 p-3">
        <Lightbulb className="mt-0.5 size-4 shrink-0 text-pending-fg" aria-hidden />
        <div className="min-w-0">
          <p className="text-base font-medium text-fg">{lt("wiz.create.tipTitle")}</p>
          <p className="mt-0.5 text-sm text-fg-subtle">{lt("wiz.create.tip")}</p>
        </div>
      </div>
    </div>
  );
}

function TokenStep({ formId, mode, status, done, onBusy, onSaved }: { formId: string; mode: WizardMode; status: TelegramStatus; done: boolean; onBusy: (busy: boolean) => void; onSaved: () => void }) {
  const { lt } = useTelegramT();
  const connect = useApiMutation("telegram_connect");
  const [token, setToken] = useState("");
  const [show, setShow] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const fieldId = useId();

  const submit = async () => {
    if (connect.isPending) return;
    const problem = tokenProblem(token);
    if (problem) {
      setError(lt(`wiz.token.${problem}`));
      document.getElementById(fieldId)?.focus();
      return;
    }
    setError(null);
    onBusy(true);
    try {
      await connect.mutateAsync({ token: token.trim() });
      // The token is not needed any more: drop it from memory and from the field.
      setToken("");
      setShow(false);
      onSaved();
    } catch (e) {
      setError(errorMessage(e));
      window.setTimeout(() => document.getElementById(fieldId)?.focus(), 0);
    } finally {
      onBusy(false);
    }
  };

  if (done && status.bot) {
    return (
      <div className="flex flex-col gap-4" role="status" aria-live="polite">
        <div className="flex items-center gap-2.5 rounded-lg bg-success-soft px-3 py-2.5 text-success-fg">
          <CheckCircle2 className="size-5 shrink-0" />
          <div>
            <p className="text-base font-medium">{lt("wiz.token.botReady")}</p>
            <p className="text-sm">{lt("wiz.token.botReadyBody")}</p>
          </div>
        </div>
        <div className="rounded-xl border border-border bg-surface p-4">
          <BotIdentity bot={status.bot} />
        </div>
      </div>
    );
  }

  return (
    <form
      id={formId}
      className="flex flex-col gap-4"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <p className="text-base text-fg-muted">{mode === "token" && status.bot ? lt("wiz.token.leadReplace", { username: status.bot.username }) : lt("wiz.token.lead")}</p>
      <FormField label={lt("wiz.token.label")} htmlFor={fieldId} error={error} hint={lt("wiz.token.hint")}>
        <Input
          id={fieldId}
          type={show ? "text" : "password"}
          mono
          value={token}
          invalid={!!error}
          disabled={connect.isPending}
          placeholder={lt("wiz.token.placeholder")}
          autoComplete="off"
          autoCorrect="off"
          autoCapitalize="off"
          spellCheck={false}
          data-1p-ignore
          data-lpignore="true"
          onChange={(e) => {
            setToken(e.target.value);
            if (error) setError(null);
          }}
          trailing={<IconButton size="xs" variant="ghost" label={show ? lt("wiz.token.hide") : lt("wiz.token.show")} icon={show ? <EyeOff /> : <Eye />} onClick={() => setShow((s) => !s)} />}
        />
      </FormField>
      <p className="flex items-start gap-2 text-sm text-fg-subtle">
        <Lock className="mt-0.5 size-3.5 shrink-0" aria-hidden />
        {lt("wiz.token.secret")}
      </p>
    </form>
  );
}
