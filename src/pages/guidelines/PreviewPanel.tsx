import { useMemo, useState } from "react";
import { Info, KeyRound, ScrollText } from "lucide-react";
import { cn } from "@/lib/cn";
import { useT, useLocalT } from "@/i18n";
import { useApiKeys, useGuidelinesPreview } from "@/lib/api/hooks";
import { toolMeta } from "@/lib/tools";
import { Badge, CodeBlock, ErrorState, FormField, Select, Skeleton, TagPicker } from "@/components/ui";
import { messages } from "./messages";

const ALL = "__all";
const TAGS = "__tags";

export function PreviewPanel({ dirty, highlightId }: { dirty: boolean; highlightId: string | null }) {
  const { t } = useT();
  const lt = useLocalT(messages);
  const { data: keys } = useApiKeys();
  const [source, setSource] = useState<string>(ALL);
  const [tagIds, setTagIds] = useState<string[]>([]);

  const keyId = source.startsWith("key:") ? source.slice(4) : null;
  const query = useGuidelinesPreview(keyId, source === TAGS ? tagIds : null);
  const key = keyId ? keys?.find((k) => k.id === keyId) : undefined;

  const options = useMemo(
    () => [
      { value: ALL, label: lt("preview.source.all") },
      ...(keys ?? [])
        .filter((k) => !k.revoked_at)
        .map((k) => ({ value: `key:${k.id}`, label: lt("preview.source.key", { name: k.name }), icon: <KeyRound /> })),
      { value: TAGS, label: lt("preview.source.tags") },
    ],
    [keys, lt],
  );

  const data = query.data;
  const count = data?.guidelines.length ?? 0;

  return (
    <div className="flex flex-col gap-5">
      <div>
        <h2 className="font-display text-lg font-bold text-fg">{lt("preview.title")}</h2>
        <p className="mt-0.5 text-sm text-fg-subtle">{lt("preview.intro")}</p>
      </div>

      {dirty ? (
        <div role="status" className="flex items-start gap-2 rounded-lg border border-pending-border bg-pending-soft px-3 py-2 text-sm text-pending-fg">
          <Info className="mt-0.5 size-4 shrink-0" />
          {lt("preview.dirty")}
        </div>
      ) : null}

      <div className="flex flex-wrap items-start gap-4">
        <FormField label={lt("preview.for")} htmlFor="gl-preview-source" className="w-64">
          <Select id="gl-preview-source" value={source} onValueChange={setSource} options={options} />
        </FormField>
        {source === TAGS ? (
          <FormField label={lt("preview.pickTags")} hint={lt("preview.pickTagsHint")} className="min-w-0 flex-1">
            <TagPicker value={tagIds} onChange={setTagIds} allowCreate={false} />
          </FormField>
        ) : null}
      </div>

      {key ? (
        <p className="-mt-2 text-sm text-fg-subtle">
          {lt("preview.keyNote", {
            tools: lt(key.scopes.tools.mode === "all" ? "preview.keyTools.all" : key.scopes.tools.mode === "tags" ? "preview.keyTools.tags" : "preview.keyTools.only"),
          })}
        </p>
      ) : null}

      {query.isPending ? (
        <div className="space-y-3">
          <Skeleton className="h-6 w-48" />
          <Skeleton className="h-40 w-full" />
        </div>
      ) : query.error ? (
        <ErrorState error={query.error} onRetry={() => void query.refetch()} />
      ) : data ? (
        <div className={cn("flex flex-col gap-5 transition-opacity", query.isFetching && "opacity-70")}>
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-base font-medium text-fg">
              {count === 0 ? lt("preview.count.zero") : count === 1 ? lt("preview.count.one") : lt("preview.count.other", { count })}
            </span>
            {data.guidelines.map((g) => (
              <Badge key={g.id} tone={g.id === highlightId ? "primary" : "outline"} icon={<ScrollText />}>
                {g.title}
              </Badge>
            ))}
          </div>

          <section className="flex flex-col gap-2">
            <div>
              <h3 className="font-display text-md font-bold text-fg">{lt("preview.instructions")}</h3>
              <p className="text-sm text-fg-subtle">{lt("preview.instructionsHint")}</p>
            </div>
            {data.instructions.trim() ? (
              <CodeBlock code={data.instructions} label="initialize → instructions" wrap maxHeight={320} />
            ) : (
              <p className="rounded-lg border border-dashed border-border-strong px-3 py-4 text-center text-sm text-fg-subtle">{lt("preview.instructionsEmpty")}</p>
            )}
          </section>

          <section className="flex flex-col gap-2">
            <div>
              <h3 className="font-display text-md font-bold text-fg">{lt("preview.tools")}</h3>
              <p className="text-sm text-fg-subtle">{lt("preview.toolsHint")}</p>
            </div>
            {data.tools.length === 0 ? (
              <p className="rounded-lg border border-dashed border-border-strong px-3 py-4 text-center text-sm text-fg-subtle">{lt("preview.toolsEmpty")}</p>
            ) : (
              data.tools.map((tool) => {
                const meta = toolMeta(tool.tool);
                return (
                  <CodeBlock
                    key={tool.tool}
                    code={tool.text}
                    wrap
                    maxHeight={200}
                    label={
                      <span className="flex items-center gap-2">
                        <meta.icon className="size-3.5" />
                        {meta.label ? t(meta.label) : tool.tool}
                        <span className="font-mono font-normal text-fg-faint">{tool.tool}</span>
                      </span>
                    }
                  />
                );
              })
            )}
          </section>
        </div>
      ) : null}
    </div>
  );
}
