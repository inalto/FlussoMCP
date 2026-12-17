import { useEffect, useRef, useState } from "react";
import { Ban, Info } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, type MessageKey } from "@/i18n";
import { Button, Dialog, KbdCombo, Textarea } from "@/components/ui";

const QUICK_REASONS: MessageKey[] = ["reject.reason.notNow", "reject.reason.wrongRecipient", "reject.reason.review", "reject.reason.notAsked", "reject.reason.askFirst"];

export interface RejectDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Number of actions being rejected (1 = single). */
  count: number;
  /** Summary of the single action, shown for context. */
  summary?: string;
  onConfirm: (note: string | null) => Promise<void>;
}

/** Reject with a reason. The reason goes back to the AI; rejecting cannot be undone. */
export function RejectDialog({ open, onOpenChange, count, summary, onConfirm }: RejectDialogProps) {
  const { t, tn } = useT();
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const ref = useRef<HTMLTextAreaElement>(null);

  useEffect(() => {
    if (open) setNote("");
  }, [open]);

  const pick = (key: MessageKey) => {
    const reason = t(key);
    setNote((cur) => (cur.trim() === "" ? reason : cur.includes(reason) ? cur : `${cur.trim()} ${reason}`));
    ref.current?.focus();
  };

  const submit = async () => {
    setBusy(true);
    try {
      await onConfirm(note.trim() || null);
      onOpenChange(false);
    } catch {
      // error already reported by a toast
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      icon={<Ban className="text-danger" />}
      title={count > 1 ? tn("reject.titleMany", count) : t("reject.title")}
      description={count === 1 ? summary : undefined}
      size="md"
      footerStart={
        <span className="flex items-center gap-1.5">
          <KbdCombo combo="mod+enter" /> {t("reject.submitHint")}
        </span>
      }
      footer={
        <>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>
            {t("common.cancel")}
          </Button>
          <Button variant="danger" loading={busy} onClick={() => void submit()}>
            {count > 1 ? tn("reject.confirmMany", count) : t("reject.confirm")}
          </Button>
        </>
      }
    >
      <div className="flex flex-col gap-3">
        <div>
          <div className="mb-1.5 text-sm font-medium text-fg-muted">{t("reject.quick")}</div>
          <div className="flex flex-wrap gap-1.5">
            {QUICK_REASONS.map((key) => {
              const active = note.includes(t(key));
              return (
                <button
                  key={key}
                  type="button"
                  onClick={() => pick(key)}
                  className={cn(
                    "h-7 rounded-full border px-2.5 text-sm transition-colors",
                    active ? "border-primary bg-primary-soft text-primary-soft-fg" : "border-border-strong bg-surface text-fg-muted hover:border-fg-faint hover:text-fg",
                  )}
                >
                  {t(key)}
                </button>
              );
            })}
          </div>
        </div>
        <div>
          <label htmlFor="reject-note" className="mb-1.5 block text-sm font-medium text-fg-muted">
            {t("reject.noteLabel")}
          </label>
          <Textarea
            id="reject-note"
            ref={ref}
            autoFocus
            rows={4}
            value={note}
            onChange={(e) => setNote(e.target.value)}
            placeholder={t("reject.placeholder")}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                e.preventDefault();
                void submit();
              }
            }}
          />
        </div>
        <div className="flex gap-2.5 rounded-lg bg-info-soft px-3 py-2.5 text-sm text-info-fg">
          <Info className="mt-0.5 size-4 shrink-0" />
          <p>{t("reject.explain")}</p>
        </div>
      </div>
    </Dialog>
  );
}
