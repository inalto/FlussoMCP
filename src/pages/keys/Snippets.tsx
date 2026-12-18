import { useMemo, useState } from "react";
import { EyeOff, KeyRound, Plug } from "lucide-react";
import { useLocalT } from "@/i18n";
import { useServerInfo, useTags } from "@/lib/api/hooks";
import { isMac } from "@/lib/hooks";
import { Button, Card, CodeBlock, ErrorState, FormField, SegmentedControl, Skeleton, TagPicker, Tabs, TabsContent } from "@/components/ui";
import { messages } from "./messages";

type Client = "desktop" | "code" | "cursor" | "http";
type Addr = "local" | "lan";

const isWindows = typeof navigator !== "undefined" && /Win/i.test(navigator.platform || navigator.userAgent);

export interface SnippetsProps {
  /** Plaintext of a key created in this session; null shows a placeholder. */
  apiKey: { name: string; plaintext: string } | null;
  onHideKey: () => void;
  hasActiveKeys: boolean;
  onNewKey: () => void;
}

export function Snippets({ apiKey, onHideKey, hasActiveKeys, onNewKey }: SnippetsProps) {
  const lt = useLocalT(messages);
  const info = useServerInfo();
  const { data: tags } = useTags();
  const [client, setClient] = useState<Client>("desktop");
  const [addr, setAddr] = useState<Addr>("local");
  const [tagIds, setTagIds] = useState<string[]>([]);

  const placeholder = lt("snip.placeholder");
  const key = apiKey?.plaintext ?? placeholder;

  const baseUrl = useMemo(() => {
    if (!info.data) return "";
    const base = addr === "lan" && info.data.lan_urls[0] ? info.data.lan_urls[0] : info.data.mcp_url;
    const names = tagIds.map((id) => tags?.find((x) => x.id === id)?.name).filter((x): x is string => !!x);
    return names.length ? `${base}?tags=${names.join(",")}` : base;
  }, [info.data, addr, tagIds, tags]);

  const snippets = useMemo(() => {
    const bridge = info.data?.bridge_path ?? "flusso-bridge";
    return {
      desktop: JSON.stringify({ mcpServers: { flusso: { command: bridge, args: ["--url", baseUrl], env: { FLUSSO_API_KEY: key } } } }, null, 2),
      code: `claude mcp add --transport http flusso "${baseUrl}" --header "Authorization: Bearer ${key}"`,
      cursor: JSON.stringify({ mcpServers: { flusso: { url: baseUrl, headers: { Authorization: `Bearer ${key}` } } } }, null, 2),
      // On Windows `curl` in PowerShell is Invoke-WebRequest, and cmd.exe has neither "\\"
      // line continuations nor single quotes: give a PowerShell command instead.
      http: isWindows
        ? [
            `Invoke-RestMethod -Method Post -Uri "${baseUrl}" \``,
            `  -Headers @{ Authorization = "Bearer ${key}"; Accept = "application/json, text/event-stream" } \``,
            `  -ContentType "application/json" \``,
            `  -Body '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'`,
          ].join("\n")
        : [
            `curl -X POST "${baseUrl}" \\`,
            `  -H "Authorization: Bearer ${key}" \\`,
            `  -H "Content-Type: application/json" \\`,
            `  -H "Accept: application/json, text/event-stream" \\`,
            `  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'`,
          ].join("\n"),
    } satisfies Record<Client, string>;
  }, [info.data?.bridge_path, baseUrl, key]);

  const desktopFile = isWindows ? "%APPDATA%\\Claude\\claude_desktop_config.json" : isMac ? "~/Library/Application Support/Claude/claude_desktop_config.json" : "~/.config/Claude/claude_desktop_config.json";
  const cursorFile = isWindows ? "%USERPROFILE%\\.cursor\\mcp.json" : "~/.cursor/mcp.json";

  const labels: Record<Client, string> = {
    desktop: lt("snip.tab.desktop"),
    code: lt("snip.tab.code"),
    cursor: lt("snip.tab.cursor"),
    http: isWindows ? lt("snip.tab.httpPs") : lt("snip.tab.http"),
  };

  return (
    <Card className="overflow-hidden">
      <div className="flex items-start gap-3 border-b border-border px-5 py-4">
        <div className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-primary-soft text-primary">
          <Plug className="size-[18px]" />
        </div>
        <div>
          <h2 className="font-display text-lg font-bold text-fg">{lt("snip.title")}</h2>
          <p className="text-sm text-fg-subtle">{lt("snip.description")}</p>
        </div>
      </div>

      <div className="flex flex-col gap-4 p-5">
        {apiKey ? (
          <div role="status" className="flex flex-wrap items-center gap-3 rounded-lg border border-success/30 bg-success-soft px-3.5 py-2.5 text-success-fg">
            <KeyRound className="size-4 shrink-0" />
            <p className="min-w-0 flex-1 text-sm">{lt("snip.noteFresh", { name: apiKey.name })}</p>
            <Button size="sm" variant="secondary" icon={<EyeOff />} onClick={onHideKey}>
              {lt("snip.hide")}
            </Button>
          </div>
        ) : (
          <div className="flex flex-wrap items-center gap-3 rounded-lg border border-border bg-surface-2 px-3.5 py-2.5">
            <p className="min-w-0 flex-1 text-sm text-fg-muted">
              {lt("snip.noteMissing", { placeholder })}
            </p>
            {!hasActiveKeys ? (
              <Button size="sm" variant="primary" onClick={onNewKey}>
                {lt("snip.createFirst")}
              </Button>
            ) : null}
          </div>
        )}

        <div className="flex flex-wrap items-start gap-x-6 gap-y-3">
          {info.data && info.data.lan_urls.length > 0 ? (
            <FormField label={lt("snip.address")}>
              <SegmentedControl<Addr>
                aria-label={lt("snip.address")}
                size="sm"
                value={addr}
                onValueChange={setAddr}
                options={[
                  { value: "local", label: lt("snip.addr.local") },
                  { value: "lan", label: lt("snip.addr.lan") },
                ]}
              />
            </FormField>
          ) : null}
          <FormField label={lt("snip.filter")} hint={lt("snip.filterHint")} className="min-w-0 flex-1 basis-72">
            <TagPicker value={tagIds} onChange={setTagIds} allowCreate={false} />
          </FormField>
        </div>

        {info.isPending ? (
          <Skeleton className="h-40 w-full" />
        ) : info.error ? (
          <ErrorState error={info.error} onRetry={() => void info.refetch()} />
        ) : (
          <Tabs<Client>
            aria-label={lt("snip.title")}
            value={client}
            onValueChange={setClient}
            items={(["desktop", "code", "cursor", "http"] as const).map((c) => ({ value: c, label: labels[c] }))}
          >
            <TabsContent value="desktop" className="flex flex-col gap-3 pt-4 outline-none">
              <Hint where={lt("snip.desktop.where", { file: desktopFile })} why={lt("snip.desktop.why")} warn={info.data?.bridge_path ? undefined : lt("snip.desktop.noBridge")} />
              <CodeBlock code={snippets.desktop} label="claude_desktop_config.json" maxHeight={300} />
            </TabsContent>
            <TabsContent value="code" className="flex flex-col gap-3 pt-4 outline-none">
              <Hint where={lt("snip.code.where")} why={lt("snip.code.why")} />
              <CodeBlock code={snippets.code} label="bash" wrap maxHeight={220} />
            </TabsContent>
            <TabsContent value="cursor" className="flex flex-col gap-3 pt-4 outline-none">
              <Hint where={lt("snip.cursor.where", { file: cursorFile })} />
              <CodeBlock code={snippets.cursor} label="mcp.json" maxHeight={300} />
            </TabsContent>
            <TabsContent value="http" className="flex flex-col gap-3 pt-4 outline-none">
              <Hint where={lt("snip.http.where")} why={lt("snip.http.why")} />
              <CodeBlock code={snippets.http} label={isWindows ? "PowerShell" : "curl"} maxHeight={300} />
            </TabsContent>
          </Tabs>
        )}
      </div>
    </Card>
  );
}

function Hint({ where, why, warn }: { where: string; why?: string; warn?: string }) {
  return (
    <div className="flex flex-col gap-1 text-sm">
      <p className="font-medium text-fg-muted">{where}</p>
      {why ? <p className="text-fg-subtle">{why}</p> : null}
      {warn ? <p className="text-pending-fg">{warn}</p> : null}
    </div>
  );
}
