import { useState } from "react";
import { FileDown, FileUp, Lock } from "lucide-react";
import { useLocalT } from "@/i18n";
import { errorMessage } from "@/lib/api";
import { useApiMutation } from "@/lib/api/hooks";
import type { ImportSelection } from "@/lib/api/types";
import { Button, FormField, Input, Switch, toast } from "@/components/ui";
import { settingsMessages } from "./messages";
import { ImportDialog } from "./ImportDialog";
import { SettingRow, SettingsSection } from "./parts";

export function ConfigSection() {
  const lt = useLocalT(settingsMessages);
  const [withSecrets, setWithSecrets] = useState(false);
  const [pass, setPass] = useState("");
  const [repeat, setRepeat] = useState("");
  const [selection, setSelection] = useState<ImportSelection | null>(null);

  const passError = pass !== "" && pass.length < 8 ? lt("passphraseShort") : null;
  const repeatError = repeat !== "" && repeat !== pass ? lt("passphraseMismatch") : null;
  const ready = !withSecrets || (pass.length >= 8 && repeat === pass);

  const doExport = useApiMutation("config_export", {
    onSuccess: (saved) => {
      if (!saved) return;
      toast.success(lt("exportDone"), { description: lt("exportDoneBody", { path: saved.path }) });
      setPass("");
      setRepeat("");
    },
    onError: (e) => toast.error(lt("exportFailed"), { description: errorMessage(e) }),
  });
  const pick = useApiMutation("config_import_pick", {
    onSuccess: (sel) => sel && setSelection(sel),
    onError: (e) => toast.error(lt("importFailed"), { description: errorMessage(e) }),
  });

  return (
    <SettingsSection id="config" title={lt("secConfig")} description={lt("secConfigDesc")}>
      <form
        className="flex flex-col gap-4 px-4 py-3.5"
        onSubmit={(e) => {
          e.preventDefault();
          if (ready) doExport.mutate({ passphrase: withSecrets ? pass : null });
        }}
      >
        <div>
          <h3 className="text-base font-medium text-fg">{lt("exportTitle")}</h3>
          <p className="mt-0.5 text-sm text-fg-subtle">{lt("exportDesc")}</p>
        </div>
        <Switch
          checked={withSecrets}
          onCheckedChange={(v) => {
            setWithSecrets(v);
            if (!v) {
              setPass("");
              setRepeat("");
            }
          }}
          label={lt("includeSecrets")}
          description={lt("includeSecretsDesc")}
        />
        {withSecrets ? (
          <div className="grid gap-3 rounded-lg border border-border bg-surface-2 p-3 animate-fade-in min-[700px]:grid-cols-2">
            <FormField label={lt("passphrase")} htmlFor="exp-pass" error={passError} hint={lt("passphraseHint")} required className="min-[700px]:col-span-2 min-[700px]:max-w-none">
              <Input id="exp-pass" type="password" autoComplete="new-password" leading={<Lock />} value={pass} invalid={!!passError} onChange={(e) => setPass(e.target.value)} />
            </FormField>
            <FormField label={lt("passphraseRepeat")} htmlFor="exp-repeat" error={repeatError} required>
              <Input id="exp-repeat" type="password" autoComplete="new-password" leading={<Lock />} value={repeat} invalid={!!repeatError} onChange={(e) => setRepeat(e.target.value)} />
            </FormField>
          </div>
        ) : null}
        <div>
          <Button type="submit" variant="secondary" icon={<FileDown />} loading={doExport.isPending} disabled={!ready}>
            {doExport.isPending ? lt("exporting") : lt("exportButton")}
          </Button>
        </div>
      </form>
      <SettingRow title={lt("importTitle")} description={lt("importDesc")}>
        <Button variant="secondary" icon={<FileUp />} loading={pick.isPending} onClick={() => pick.mutate({})}>
          {pick.isPending ? lt("importPicking") : lt("importButton")}
        </Button>
      </SettingRow>
      <ImportDialog selection={selection} onClose={() => setSelection(null)} />
    </SettingsSection>
  );
}
