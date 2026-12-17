import { useEffect, useState } from "react";
import { AlertTriangle, Check, Copy, KeyRound } from "lucide-react";
import { useLocalT, useT } from "@/i18n";
import { copyText } from "@/lib/clipboard";
import type { CreatedApiKey } from "@/lib/api/types";
import { Button, ConfirmDialog, Dialog, toast } from "@/components/ui";
import { messages } from "./messages";

export interface RevealDialogProps {
  created: CreatedApiKey | null;
  onClose: (showSnippets: boolean) => void;
}

/** One-time display of a new key. Closing without copying asks first. */
export function RevealDialog({ created, onClose }: RevealDialogProps) {
  const { t } = useT();
  const lt = useLocalT(messages);
  const [copied, setCopied] = useState(false);
  const [leaving, setLeaving] = useState(false);

  useEffect(() => {
    setCopied(false);
    setLeaving(false);
  }, [created?.key.id]);

  const copy = async () => {
    if (!created) return;
    try {
      await copyText(created.plaintext);
      setCopied(true);
      toast.success(lt("reveal.copied"));
    } catch {
      toast.error(lt("reveal.copied"), { description: t("common.copyFailed") });
    }
  };

  const requestClose = (showSnippets: boolean) => {
    if (copied) onClose(showSnippets);
    else setLeaving(true);
  };

  return (
    <>
      <Dialog
        open={!!created}
        onOpenChange={(open) => !open && requestClose(false)}
        icon={<KeyRound />}
        title={lt("reveal.title")}
        description={created ? lt("reveal.description", { name: created.key.name }) : undefined}
        size="md"
        dismissOnOutside={false}
        footerStart={
          <Button variant="link" onClick={() => requestClose(true)}>
            {lt("reveal.showSnippets")}
          </Button>
        }
        footer={
          <Button variant="primary" icon={copied ? <Check /> : undefined} onClick={() => requestClose(false)}>
            {lt("reveal.done")}
          </Button>
        }
      >
        {created ? (
          <div className="flex flex-col gap-4">
            <div className="flex flex-col gap-2">
              <span className="text-sm font-medium text-fg-muted" id="reveal-key-label">
                {lt("reveal.key")}
              </span>
              <div className="flex items-stretch gap-2">
                <code
                  aria-labelledby="reveal-key-label"
                  className="selectable min-w-0 flex-1 rounded-lg border border-border-strong bg-surface-2 px-3 py-2.5 font-mono text-base leading-relaxed break-all text-fg"
                >
                  {created.plaintext}
                </code>
                <Button variant={copied ? "secondary" : "primary"} icon={copied ? <Check className="text-success" /> : <Copy />} onClick={() => void copy()} className="h-auto">
                  {copied ? lt("reveal.copied") : lt("reveal.copy")}
                </Button>
              </div>
            </div>
            <div role="alert" className="flex items-start gap-2.5 rounded-lg border border-pending-border bg-pending-soft px-3.5 py-3 text-pending-fg">
              <AlertTriangle className="mt-0.5 size-4 shrink-0" />
              <div>
                <p className="text-base font-medium">{lt("reveal.warnTitle")}</p>
                <p className="mt-0.5 text-sm">{lt("reveal.warnBody")}</p>
              </div>
            </div>
          </div>
        ) : null}
      </Dialog>

      <ConfirmDialog
        open={leaving}
        onOpenChange={setLeaving}
        title={lt("reveal.leaveTitle")}
        description={lt("reveal.leaveBody")}
        confirmLabel={lt("reveal.leaveConfirm")}
        cancelLabel={lt("reveal.keep")}
        onConfirm={() => {
          setLeaving(false);
          onClose(false);
        }}
      />
    </>
  );
}
