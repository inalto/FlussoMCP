import { useMemo, useState, type ReactNode } from "react";
import {
  AlertOctagon,
  Ban,
  Check,
  CheckCircle2,
  ChevronRight,
  Clock,
  Copy,
  Hourglass,
  KeyRound,
  MoreHorizontal,
  PencilLine,
  Repeat,
  ScrollText,
  Undo2,
  XCircle,
} from "lucide-react";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { useNow } from "@/lib/hooks";
import { formatDateTime, formatRelative, prettyJson } from "@/lib/format";
import { copyText } from "@/lib/clipboard";
import { navigate } from "@/lib/router";
import { isPermanentDelete } from "@/lib/rules";
import type { Action, Guideline, JsonValue, Tag, ToolInfo } from "@/lib/api/types";
import {
  Badge,
  Button,
  CodeBlock,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  IconButton,
  Skeleton,
  Spinner,
  TagList,
  toast,
} from "@/components/ui";
import { ActionIcon, StatusBadge } from "./ActionList";
import { PreviewView } from "./previews";
import { ChangesView } from "./EditApproveDialog";

interface ActionDetailProps {
  action: Action;
  tools: ToolInfo[] | undefined;
  guidelines: Guideline[] | undefined;
  tags: Tag[] | undefined;
  onApprove: () => void;
  onReject: () => void;
  onEdit: () => void;
  onRule: () => void;
  /** Disable approve/reject while the server is paused? (No: decisions still work.) */
  busy?: boolean;
}

export function ActionDetail({ action, tools, guidelines, tags, onApprove, onReject, onEdit, onRule, busy }: ActionDetailProps) {
  const { t, language } = useT();
  const now = useNow(15_000);
  const tool = tools?.find((x) => x.name === action.tool);
  const pending = action.status === "pending";
  const inFlight = action.status === "approved" || action.status === "executing";
  const permanent = isPermanentDelete(action);

  const applied = useMemo(() => {
    if (!guidelines) return [];
    const toolTags = tool?.tag_ids ?? [];
    return guidelines.filter((g) => g.enabled && (g.scope === "global" || g.tag_ids.some((id) => toolTags.includes(id))));
  }, [guidelines, tool]);

  const expiresMs = action.expires_at ? Date.parse(action.expires_at) - now : null;
  const expiringSoon = pending && expiresMs !== null && expiresMs < 3_600_000;

  return (
    <div className="@container flex min-h-0 flex-1 flex-col">
      {/* Header + decision bar */}
      <div className="shrink-0 border-b border-border bg-surface px-6 pt-5 pb-4">
        <div className="flex items-start gap-3.5">
          <ActionIcon tool={action.tool} size="lg" />
          <div className="min-w-0 flex-1">
            <h2 className="selectable font-display text-xl leading-snug font-bold break-words text-fg">{action.summary}</h2>
            <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-fg-subtle">
              {!pending ? <StatusBadge status={action.status} size="md" /> : null}
              <Meta icon={<KeyRound />} title={t("detail.requestedBy")}>
                {action.api_key_name ?? t("detail.unknownKey")}
              </Meta>
              <Meta icon={<Clock />} title={formatDateTime(action.created_at, language)}>
                {formatRelative(action.created_at, now, language)}
              </Meta>
              <span className="font-mono text-xs" title={tool?.title}>
                {action.tool}
              </span>
              {action.resource_label ? <span className="truncate">{action.resource_label}</span> : null}
              {tool?.tag_ids.length ? <TagList ids={tool.tag_ids} tags={tags} max={3} /> : null}
            </div>
          </div>
          {!pending ? <MoreMenu action={action} /> : null}
        </div>

        {pending ? (
          <div className="mt-4 flex items-center gap-2">
            {permanent ? (
              <Button variant="danger" icon={<AlertOctagon />} shortcut="A" onClick={onApprove} disabled={busy}>
                {t("operation.permanentApprove")}
              </Button>
            ) : (
              <Button variant="primary" icon={<Check />} shortcut="A" onClick={onApprove} disabled={busy}>
                {t("queue.approve")}
              </Button>
            )}
            <Button variant="secondary" icon={<PencilLine />} shortcut="E" onClick={onEdit}>
              <span className="hidden @lg:inline">{t("queue.editApprove")}</span>
              <span className="@lg:hidden">{t("queue.edit")}</span>
            </Button>
            <Button variant="danger-soft" icon={<Ban />} shortcut="R" onClick={onReject}>
              {t("queue.reject")}
            </Button>
            <div className="flex-1" />
            <Button variant="ghost" icon={<Repeat />} onClick={onRule} className="hidden @3xl:inline-flex">
              {t("queue.alwaysApprove")}
            </Button>
            <MoreMenu action={action} onRule={onRule} />
          </div>
        ) : null}
        {expiringSoon && expiresMs !== null ? (
          <p className="mt-3 flex items-center gap-1.5 text-sm text-pending-fg">
            <Hourglass className="size-3.5" />
            {expiresMs > 0 ? t("detail.expiresIn", { time: formatRelative(action.expires_at, now, language) }) : t("detail.expiring")}
          </p>
        ) : null}
      </div>

      {/* Body */}
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex max-w-[880px] flex-col gap-5 px-6 py-5">
          {inFlight ? (
            <Outcome tone="info" icon={<Spinner className="size-4" />} title={t("detail.executing")}>
              {t("detail.executingHint")}
            </Outcome>
          ) : null}
          {!pending && !inFlight ? <OutcomePanel action={action} /> : null}

          {action.preview ? (
            <PreviewView preview={action.preview} />
          ) : (
            <div className="rounded-xl border border-border bg-surface px-4 py-6 text-center text-base text-fg-subtle">{t("detail.noPreview")}</div>
          )}

          {action.original_args !== null ? (
            <Collapsible title={t("detail.editedTitle")} icon={<PencilLine />} badge={<Badge tone="pending" size="sm">{t("detail.edited")}</Badge>} defaultOpen>
              <ChangesView before={action.original_args} after={action.args} />
            </Collapsible>
          ) : null}

          <Collapsible
            title={t("detail.guidelines")}
            icon={<ScrollText />}
            badge={<span className="text-xs text-fg-subtle tabular">{applied.length}</span>}
            defaultOpen={false}
          >
            {applied.length === 0 ? (
              <p className="text-base text-fg-subtle">
                {t("detail.noGuidelines")}{" "}
                <button type="button" className="font-medium text-primary hover:underline" onClick={() => navigate("guidelines")}>
                  {t("detail.addGuideline")}
                </button>
              </p>
            ) : (
              <ol className="flex flex-col gap-3">
                {applied.map((g) => (
                  <li key={g.id} className="rounded-lg border border-border bg-surface px-3.5 py-3">
                    <div className="flex items-center gap-2">
                      <span className="font-medium text-fg">{g.title}</span>
                      {g.scope === "global" ? (
                        <Badge size="sm" tone="outline">
                          {t("detail.global")}
                        </Badge>
                      ) : (
                        <TagList ids={g.tag_ids} tags={tags} max={3} />
                      )}
                    </div>
                    <p className="selectable mt-1 text-sm leading-relaxed whitespace-pre-wrap text-fg-muted">{g.body}</p>
                  </li>
                ))}
              </ol>
            )}
          </Collapsible>

          <Collapsible title={t("detail.rawArgs")} icon={<span className="font-mono text-xs font-bold">{"{}"}</span>} defaultOpen={false}>
            <CodeBlock code={prettyJson(action.args)} maxHeight={420} />
            {action.original_args !== null ? (
              <div className="mt-3">
                <div className="mb-1.5 text-sm font-medium text-fg-muted">{t("detail.originalArgs")}</div>
                <CodeBlock code={prettyJson(action.original_args)} maxHeight={320} />
              </div>
            ) : null}
          </Collapsible>

          <p className="pb-2 text-xs text-fg-faint selectable">
            ID <span className="font-mono">{action.id}</span>
          </p>
        </div>
      </div>
    </div>
  );
}

function Meta({ icon, children, title }: { icon: ReactNode; children: ReactNode; title?: string }) {
  return (
    <span className="flex min-w-0 items-center gap-1 [&_svg]:size-3.5 [&_svg]:shrink-0" title={title}>
      {icon}
      <span className="truncate">{children}</span>
    </span>
  );
}

function MoreMenu({ action, onRule }: { action: Action; onRule?: () => void }) {
  const { t } = useT();
  const copy = (text: string) =>
    copyText(text)
      .then(() => toast.success(t("common.copied")))
      .catch(() => toast.error(t("common.copyFailed")));
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <IconButton label={t("common.more")} icon={<MoreHorizontal />} variant="ghost" />
      </DropdownMenuTrigger>
      <DropdownMenuContent className="w-64">
        {onRule ? (
          <>
            <DropdownMenuItem icon={<Repeat />} onSelect={onRule} description={t("queue.alwaysApproveHint")}>
              {t("queue.alwaysApprove")}
            </DropdownMenuItem>
            <DropdownMenuSeparator />
          </>
        ) : null}
        <DropdownMenuItem icon={<Copy />} onSelect={() => void copy(prettyJson(action.args))}>
          {t("detail.copyArgs")}
        </DropdownMenuItem>
        <DropdownMenuItem icon={<Copy />} onSelect={() => void copy(action.id)}>
          {t("detail.copyId")}
        </DropdownMenuItem>
        <DropdownMenuItem icon={<ScrollText />} onSelect={() => navigate("activity", { action: action.id })}>
          {t("detail.openActivity")}
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function Collapsible({
  title,
  icon,
  badge,
  defaultOpen,
  children,
}: {
  title: ReactNode;
  icon?: ReactNode;
  badge?: ReactNode;
  defaultOpen?: boolean;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(!!defaultOpen);
  return (
    <section className="rounded-xl border border-border bg-surface-2/60">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center gap-2 rounded-xl px-4 py-2.5 text-left text-base font-medium text-fg-muted hover:text-fg"
      >
        <ChevronRight className={cn("size-4 shrink-0 text-fg-subtle transition-transform duration-(--duration-fast)", open && "rotate-90")} />
        {icon ? <span className="flex size-4 items-center justify-center text-fg-subtle [&_svg]:size-4">{icon}</span> : null}
        <span className="flex-1">{title}</span>
        {badge}
      </button>
      {open ? <div className="border-t border-border px-4 py-3.5">{children}</div> : null}
    </section>
  );
}

function Outcome({ tone, icon, title, children, aside }: { tone: "success" | "danger" | "neutral" | "info"; icon: ReactNode; title: ReactNode; children?: ReactNode; aside?: ReactNode }) {
  const styles = {
    success: "border-success/35 bg-success-soft text-success-fg",
    danger: "border-danger/40 bg-danger-soft text-danger-fg",
    neutral: "border-border bg-surface-2 text-fg-muted",
    info: "border-info/30 bg-info-soft text-info-fg",
  }[tone];
  return (
    <div className={cn("flex gap-3 rounded-xl border px-4 py-3.5", styles)} role="status">
      <span className="mt-0.5 shrink-0 [&_svg]:size-[18px]">{icon}</span>
      <div className="min-w-0 flex-1">
        <div className="font-semibold">{title}</div>
        {children ? <div className="mt-1 text-sm break-words opacity-95">{children}</div> : null}
      </div>
      {aside}
    </div>
  );
}

function decidedByLabel(t: ReturnType<typeof useT>["t"], action: Pick<Action, "decided_by" | "decided_by_name">): string {
  const d = action.decided_by;
  if (!d) return "";
  if (d.startsWith("rule:")) return t("decided.rule");
  // Decided from the phone: the name of the approver, as it was at that moment.
  if (d.startsWith("telegram:")) return action.decided_by_name ? t("decided.telegram", { name: action.decided_by_name }) : t("decided.telegramUnknown");
  if (d === "user" || d === "auto" || d === "key" || d === "system") return t(`decided.${d}`);
  return d;
}

function ResultView({ result }: { result: JsonValue }) {
  const { t } = useT();
  if (result !== null && typeof result === "object" && !Array.isArray(result)) {
    const entries = Object.entries(result);
    const flat = entries.every(([, v]) => v === null || typeof v !== "object" || (Array.isArray(v) && v.every((x) => typeof x !== "object")));
    if (flat && entries.length > 0 && entries.length <= 8) {
      return (
        <dl className="mt-2 grid grid-cols-[max-content_1fr] gap-x-4 gap-y-1 text-sm">
          {entries.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="font-mono text-xs leading-5 opacity-80">{k}</dt>
              <dd className="selectable min-w-0 font-mono text-xs leading-5 break-all">{Array.isArray(v) ? v.join(", ") : v === null ? "—" : String(v)}</dd>
            </div>
          ))}
        </dl>
      );
    }
  }
  return <CodeBlock className="mt-2" code={prettyJson(result)} maxHeight={240} label={t("detail.result")} />;
}

function OutcomePanel({ action }: { action: Action }) {
  const { t, language } = useT();
  const when = action.decided_at ? formatDateTime(action.decided_at, language) : "";
  const by = decidedByLabel(t, action);
  const decided = by ? t("detail.decided", { by, when }) : when;
  switch (action.status) {
    case "done":
      return (
        <Outcome tone="success" icon={<CheckCircle2 />} title={t("detail.done")}>
          <span>{decided}</span>
          {action.result !== null ? <ResultView result={action.result} /> : null}
        </Outcome>
      );
    case "failed":
      return (
        <Outcome tone="danger" icon={<AlertOctagon />} title={t("detail.failed")}>
          <p className="selectable font-medium">{action.error}</p>
          <p className="mt-1 opacity-80">{decided}</p>
          <p className="mt-1 opacity-80">{t("detail.failedHint")}</p>
        </Outcome>
      );
    case "rejected":
      return (
        <Outcome tone="neutral" icon={<XCircle />} title={t("detail.rejected")}>
          {action.decision_note ? (
            <p>
              {t("detail.reasonSent")} <span className="selectable font-medium text-fg">«{action.decision_note}»</span>
            </p>
          ) : (
            <p>{t("detail.noReason")}</p>
          )}
          <p className="mt-1 opacity-80">{decided}</p>
        </Outcome>
      );
    case "expired":
      return (
        <Outcome tone="neutral" icon={<Hourglass />} title={t("detail.expired")}>
          {t("detail.expiredHint")}
        </Outcome>
      );
    case "cancelled":
      return (
        <Outcome tone="neutral" icon={<Undo2 />} title={t("detail.cancelled")}>
          {action.decision_note ?? t("detail.cancelledHint")}
        </Outcome>
      );
    default:
      return null;
  }
}

export function ActionDetailSkeleton() {
  return (
    <div className="flex flex-1 flex-col" aria-hidden>
      <div className="border-b border-border bg-surface px-6 pt-5 pb-4">
        <div className="flex gap-3.5">
          <Skeleton className="size-10 rounded-lg" />
          <div className="flex flex-1 flex-col gap-2">
            <Skeleton className="h-5 w-3/4" />
            <Skeleton className="h-3.5 w-1/2" />
          </div>
        </div>
        <div className="mt-4 flex gap-2">
          <Skeleton className="h-8 w-28" />
          <Skeleton className="h-8 w-28" />
          <Skeleton className="h-8 w-24" />
        </div>
      </div>
      <div className="flex flex-col gap-4 px-6 py-5">
        <Skeleton className="h-28" />
        <Skeleton className="h-64" />
      </div>
    </div>
  );
}
