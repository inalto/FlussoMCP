import { ExternalLink, FolderOpen } from "lucide-react";
import { useLocalT } from "@/i18n";
import { errorMessage, invoke } from "@/lib/api";
import { openExternal } from "@/lib/clipboard";
import { useAppInfo } from "@/lib/api/hooks";
import type { MasterKeySource } from "@/lib/api/types";
import { BrandMark } from "@/components/shell/brand";
import { Button, CopyButton, ErrorState, Skeleton, toast } from "@/components/ui";
import { settingsMessages, type SettingsKey } from "./messages";
import { SettingsSection } from "./parts";

const REPO = "https://github.com/inalto/FlussoMCP";
const VAULT_LABEL: Record<MasterKeySource, SettingsKey> = { keychain: "vaultKeychain", file: "vaultFile", provided: "vaultProvided" };

export function AboutSection() {
  const lt = useLocalT(settingsMessages);
  const info = useAppInfo();
  const data = info.data;

  return (
    <SettingsSection id="about" title={lt("secAbout")} description={lt("secAboutDesc")}>
      {info.isError ? (
        <ErrorState error={info.error} onRetry={() => void info.refetch()} />
      ) : !data ? (
        <div className="flex flex-col gap-3 p-4" aria-hidden>
          <Skeleton className="h-10" />
          <Skeleton className="h-5 w-2/3" />
          <Skeleton className="h-5 w-1/2" />
        </div>
      ) : (
        <>
          <div className="flex items-center gap-3.5 px-4 py-4">
            <BrandMark className="size-11 shrink-0" />
            <div className="min-w-0 flex-1">
              <p className="font-display text-lg font-bold text-fg">{data.name}</p>
              <p className="text-sm text-fg-subtle">
                {lt("version")} <span className="tabular text-fg-muted">{data.version}</span> · {data.os} · {data.arch}
              </p>
              <p className="mt-0.5 text-sm text-fg-subtle">
                {lt("madeBy")} <span className="text-fg-muted">Martini Multimedia s.a.s.</span> · {lt("author")}{" "}
                <span className="text-fg-muted">Alain Martini</span>
              </p>
            </div>
          </div>
          <PathRow label={lt("dataFolder")} value={data.data_dir} action={<OpenFolder />} />
          <PathRow label={lt("database")} value={data.db_path} />
          <PathRow label={lt("backupsFolder")} value={data.backups_dir} />
          <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-3">
            <span className="text-sm text-fg-subtle">{lt("secretsStore")}</span>
            <span className="text-base text-fg">{lt(VAULT_LABEL[data.vault])}</span>
          </div>
          <div className="flex flex-wrap items-center gap-2 px-4 py-3">
            <Button size="sm" variant="secondary" iconRight={<ExternalLink />} onClick={() => void openExternal(REPO)}>
              {lt("linkRepo")}
            </Button>
            <Button size="sm" variant="secondary" iconRight={<ExternalLink />} onClick={() => void openExternal(`${REPO}/issues`)}>
              {lt("linkIssues")}
            </Button>
            <Button size="sm" variant="secondary" iconRight={<ExternalLink />} onClick={() => void openExternal(`${REPO}/releases`)}>
              {lt("linkReleases")}
            </Button>
          </div>
          <p className="px-4 py-3 text-sm text-fg-subtle">{lt("aboutNote")}</p>
        </>
      )}
    </SettingsSection>
  );
}

function PathRow({ label, value, action }: { label: string; value: string; action?: React.ReactNode }) {
  return (
    <div className="flex flex-col gap-1 px-4 py-3">
      <span className="text-sm text-fg-subtle">{label}</span>
      <div className="flex items-center gap-1 rounded-md border border-border bg-surface-2 py-0.5 pr-1 pl-3">
        <code className="min-w-0 flex-1 truncate font-mono text-sm text-fg selectable" title={value}>
          {value}
        </code>
        <CopyButton value={value} size="sm" />
        {action}
      </div>
    </div>
  );
}

function OpenFolder() {
  const lt = useLocalT(settingsMessages);
  return (
    <Button
      size="sm"
      variant="ghost"
      icon={<FolderOpen />}
      onClick={() => void invoke("open_data_dir").catch((e) => toast.error(lt("openFolderFailed"), { description: errorMessage(e) }))}
    >
      {lt("openFolder")}
    </Button>
  );
}
