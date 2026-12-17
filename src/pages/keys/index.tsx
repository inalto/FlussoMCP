import { useCallback, useEffect, useRef, useState } from "react";
import { Plus } from "lucide-react";
import { useT, useLocalT } from "@/i18n";
import { useApiKeys } from "@/lib/api/hooks";
import type { CreatedApiKey } from "@/lib/api/types";
import { useHotkey } from "@/lib/hooks";
import { navigate, useRoute } from "@/lib/router";
import { Button, PageHeader, Section } from "@/components/ui";
import { KeyList } from "./KeyList";
import { KeyWizard } from "./KeyWizard";
import { RevealDialog } from "./RevealDialog";
import { Snippets } from "./Snippets";
import { StatusCard } from "./StatusCard";
import { messages } from "./messages";

export default function KeysPage() {
  const { t } = useT();
  const lt = useLocalT(messages);
  const route = useRoute();
  const keysQ = useApiKeys();
  const [wizardOpen, setWizardOpen] = useState(false);
  const [revealed, setRevealed] = useState<CreatedApiKey | null>(null);
  /** Plaintext of the key created in this visit; dropped when the page unmounts. */
  const [fresh, setFresh] = useState<{ id: string; name: string; plaintext: string } | null>(null);
  const snippetsRef = useRef<HTMLDivElement>(null);

  // #/keys?new=1 opens the wizard (used by the empty state of the Queue); then clean the URL.
  const wantsNew = route.page === "keys" && route.params.get("new") === "1";
  useEffect(() => {
    if (wantsNew) {
      setWizardOpen(true);
      navigate("keys");
    }
  }, [wantsNew]);

  useHotkey("n", () => setWizardOpen(true));

  const scrollToSnippets = useCallback(() => {
    requestAnimationFrame(() => snippetsRef.current?.scrollIntoView({ behavior: "smooth", block: "start" }));
  }, []);

  // Existing keys cannot be revealed: only the one created in this visit is substituted.
  const useKeyInSnippets = () => scrollToSnippets();

  const activeKeys = (keysQ.data ?? []).filter((k) => !k.revoked_at);
  const freshStillValid = fresh && keysQ.data?.some((k) => k.id === fresh.id && !k.revoked_at) ? fresh : null;

  return (
    <div className="flex h-full min-h-0 flex-col">
      <PageHeader
        title={t("nav.keys")}
        description={lt("subtitle")}
        actions={
          <Button variant="primary" icon={<Plus />} shortcut="N" onClick={() => setWizardOpen(true)}>
            {lt("newKey")}
          </Button>
        }
      />
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-[920px] flex-col gap-8 px-6 py-5">
          <StatusCard />

          <Section title={lt("keys.title")} description={lt("keys.description")} card={false}>
            <KeyList onNew={() => setWizardOpen(true)} onUseInSnippets={useKeyInSnippets} />
          </Section>

          <div ref={snippetsRef} className="scroll-mt-4">
            <Snippets
              apiKey={freshStillValid}
              onHideKey={() => setFresh(null)}
              hasActiveKeys={activeKeys.length > 0}
              onNewKey={() => setWizardOpen(true)}
            />
          </div>
        </div>
      </div>

      <KeyWizard open={wizardOpen} onOpenChange={setWizardOpen} onCreated={(created) => {
          setRevealed(created);
          setFresh({ id: created.key.id, name: created.key.name, plaintext: created.plaintext });
        }} />
      <RevealDialog
        created={revealed}
        onClose={(showSnippets) => {
          setRevealed(null);
          if (showSnippets) scrollToSnippets();
        }}
      />
    </div>
  );
}
