import { ArrowRight, ChevronDown, ChevronUp, CircleAlert, CircleCheck } from "lucide-react";
import { useLocalT, useT } from "@/i18n";
import { formatDateTime, formatDuration } from "@/lib/format";
import { navigate } from "@/lib/router";
import { toolMeta, familyTileClass } from "@/lib/tools";
import { useAction } from "@/lib/api/hooks";
import type { ActivityEntry } from "@/lib/api/types";
import { Badge, Button, CopyButton, IconButton, Sheet } from "@/components/ui";
import { cn } from "@/lib/cn";
import { activityMessages } from "./messages";
import { KindBadge, OriginBadge, kindIcon } from "./parts";

interface Props {
  entry: ActivityEntry | null;
  onClose: () => void;
  onPrev?: () => void;
  onNext?: () => void;
}

/** Right drawer with the full detail of one log entry and a link to its action. */
export function ActivityDetail({ entry, onClose, onPrev, onNext }: Props) {
  const lt = useLocalT(activityMessages);
  const { t, language } = useT();
  const meta = toolMeta(entry?.tool);
  const action = useAction(entry?.action_id);
  const Icon = entry?.tool ? meta.icon : entry ? kindIcon(entry.kind) : meta.icon;

  const openAction = () => {
    if (!entry?.action_id) return;
    const live = action.data && ["pending", "approved", "executing"].includes(action.data.status);
    navigate("queue", { tab: live ? "pending" : "history", id: entry.action_id });
  };

  return (
    <Sheet
      open={entry !== null}
      onOpenChange={(open) => !open && onClose()}
      title={lt("detailTitle")}
      description={entry ? formatDateTime(entry.ts, language) : undefined}
      width={460}
      footer={
        <>
          <IconButton label={lt("detailPrev")} shortcut="K" icon={<ChevronUp />} variant="secondary" onClick={onPrev} disabled={!onPrev} tooltipSide="top" />
          <IconButton label={lt("detailNext")} shortcut="J" icon={<ChevronDown />} variant="secondary" onClick={onNext} disabled={!onNext} tooltipSide="top" />
          <span className="flex-1" />
          <Button variant="secondary" onClick={onClose}>
            {t("common.close")}
          </Button>
        </>
      }
    >
      {entry ? (
        <div className="flex flex-col gap-5">
          <div className="flex items-start gap-3">
            <span className={cn("flex size-10 shrink-0 items-center justify-center rounded-xl [&_svg]:size-5", familyTileClass(entry.tool ? meta.family : "system", !entry.ok))}>
              <Icon />
            </span>
            <div className="min-w-0 flex-1">
              <p className="text-md font-medium text-fg selectable">{entry.summary}</p>
              <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                <KindBadge kind={entry.kind} />
                {entry.ok ? (
                  <Badge tone="success" icon={<CircleCheck />}>
                    {lt("resultOk")}
                  </Badge>
                ) : (
                  <Badge tone="danger" icon={<CircleAlert />}>
                    {lt("resultError")}
                  </Badge>
                )}
              </div>
            </div>
          </div>

          {entry.error ? (
            <div role="alert" className="rounded-lg border border-danger/30 bg-danger-soft px-3 py-2.5">
              <p className="text-xs font-semibold tracking-wide text-danger-fg uppercase">{lt("errorTitle")}</p>
              <p className="mt-1 text-base break-words text-danger-fg selectable">{entry.error}</p>
            </div>
          ) : null}

          <dl className="grid grid-cols-[110px_1fr] gap-x-3 gap-y-2.5 text-base">
            <Row label={lt("fieldTool")}>
              {entry.tool ? (
                <span className="flex flex-col">
                  {meta.label ? <span className="text-fg">{t(meta.label)}</span> : null}
                  <span className="font-mono text-sm text-fg-subtle selectable">{entry.tool}</span>
                </span>
              ) : (
                <span className="text-fg-subtle">—</span>
              )}
            </Row>
            <Row label={lt("fieldKey")}>
              {entry.api_key_name ? (
                <span className="text-fg selectable">{entry.api_key_name}</span>
              ) : (
                <span className="text-fg-subtle">{lt("noKey")}</span>
              )}
            </Row>
            {entry.origin === "telegram" ? (
              <Row label={lt("fieldOrigin")}>
                <span className="flex flex-col items-start gap-1">
                  <OriginBadge actor={entry.actor} className="max-w-full" />
                  <span className="text-sm text-fg-subtle">{lt("originHint")}</span>
                </span>
              </Row>
            ) : null}
            <Row label={lt("fieldDuration")}>
              {entry.duration_ms !== null ? (
                <span className="tabular text-fg">{formatDuration(entry.duration_ms, language)}</span>
              ) : (
                <span className="text-fg-subtle">{lt("noDuration")}</span>
              )}
            </Row>
            <Row label={lt("fieldId")}>
              <span className="flex items-center gap-1">
                <span className="truncate font-mono text-sm text-fg-muted selectable">{entry.id}</span>
                <CopyButton value={entry.id} size="xs" />
              </span>
            </Row>
          </dl>

          {entry.action_id ? (
            <div className="rounded-lg border border-border bg-surface-2 p-3">
              <p className="text-sm font-medium text-fg-muted">{lt("fieldAction")}</p>
              <p className="mt-0.5 font-mono text-sm text-fg-subtle selectable">{entry.action_id}</p>
              {action.data ? (
                <p className="mt-1.5 text-sm text-fg-muted">
                  {action.data.summary}
                  <span className="text-fg-subtle"> · {lt("actionStatus", { status: t(`status.${action.data.status}`) })}</span>
                </p>
              ) : action.isError ? (
                <p className="mt-1.5 text-sm text-fg-subtle">{lt("actionGone")}</p>
              ) : null}
              <Button className="mt-3" size="sm" variant="secondary" iconRight={<ArrowRight />} onClick={openAction}>
                {lt("openAction")}
              </Button>
            </div>
          ) : null}
        </div>
      ) : null}
    </Sheet>
  );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <>
      <dt className="pt-px text-sm text-fg-subtle">{label}</dt>
      <dd className="min-w-0">{children}</dd>
    </>
  );
}
