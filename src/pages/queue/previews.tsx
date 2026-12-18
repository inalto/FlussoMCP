import { useEffect, useMemo, useRef, useState } from "react";
import { AlertOctagon, AlertTriangle, ArrowRight, BellOff, Bot, Columns2, CornerUpLeft, FileWarning, Megaphone, Paperclip, Rows3, User, Users, WrapText } from "lucide-react";
import { useTelegramChats } from "@/lib/api/hooks";
import { cn } from "@/lib/cn";
import { useT } from "@/i18n";
import { formatBytes } from "@/lib/format";
import { useLocalPref } from "@/lib/hooks";
import type { ActionPreview, EmailPreview, FilePreview, MailAddress, OperationPreview, TelegramPreview } from "@/lib/api/types";
import { duplicateTitles, initials } from "@/lib/telegram";
import { Badge, DiffStat, DiffView, IconButton, SegmentedControl, parseUnifiedDiff } from "@/components/ui";

export function PreviewView({ preview }: { preview: ActionPreview }) {
  switch (preview.type) {
    case "email":
      return <EmailPreviewView preview={preview} />;
    case "file":
      return <FilePreviewView preview={preview} />;
    case "operation":
      return <OperationPreviewView preview={preview} />;
    case "telegram":
      return <TelegramPreviewView preview={preview} />;
  }
}

// ---------------------------------------------------------------------------------------------
// Telegram message: the chat it goes to and the exact text, as a chat bubble
// ---------------------------------------------------------------------------------------------

const TG_KIND_ICON = { private: User, group: Users, supergroup: Users, channel: Megaphone } as const;

export function TelegramPreviewView({ preview }: { preview: TelegramPreview }) {
  const { t, tn } = useT();
  const KindIcon = TG_KIND_ICON[preview.chat_kind];
  // The name is the one the user allowed; whoever is on the other side may have renamed the
  // chat since, or another chat may carry the same name: say so, with what does not change.
  const chats = useTelegramChats().data ?? [];
  const chat = chats.find((c) => c.id === preview.chat_id);
  const username = chat?.username ?? preview.chat_username;
  const twin = duplicateTitles(chats.filter((c) => c.access === "allowed" || c.id === preview.chat_id)).has(preview.chat_id);
  return (
    <div className="overflow-hidden rounded-xl border border-border bg-surface shadow-xs">
      <header className="flex items-center gap-3 border-b border-border px-5 py-3">
        <span aria-hidden className="flex size-9 shrink-0 items-center justify-center rounded-full bg-telegram-soft font-display text-sm font-bold text-telegram-fg">
          {initials(preview.chat_title)}
        </span>
        <div className="min-w-0 flex-1">
          <h3 className="selectable truncate font-display text-md font-bold text-fg">{preview.chat_title}</h3>
          <p className="flex items-center gap-1.5 text-sm text-fg-subtle">
            <KindIcon className="size-3.5 shrink-0" aria-hidden />
            <span className="min-w-0 truncate">
              {t(`tg.kind.${preview.chat_kind}`)}
              {username ? <span className="selectable font-mono"> · @{username}</span> : null}
              <span className="selectable font-mono"> · {t("tg.id", { id: preview.chat_tg_id })}</span>
            </span>
          </p>
        </div>
        {preview.silent ? (
          <Badge tone="neutral" size="sm" icon={<BellOff />} title={t("tg.silentHint")} className="shrink-0">
            {t("tg.silent")}
          </Badge>
        ) : null}
        <Badge tone="outline" size="sm" className="shrink-0">
          {t("tg.message")}
        </Badge>
      </header>
      {chat?.live_title || twin ? (
        <p role="alert" className="flex items-start gap-2 border-b border-pending-border bg-pending-soft px-5 py-2.5 text-sm text-pending-fg">
          <AlertTriangle className="mt-0.5 size-3.5 shrink-0" aria-hidden />
          <span>
            {chat?.live_title ? t("tg.renamed", { name: chat.live_title }) : null}
            {chat?.live_title && twin ? " " : null}
            {twin ? t("tg.duplicate") : null}
          </span>
        </p>
      ) : null}
      <div className="flex flex-col items-end gap-2 bg-surface-2 px-5 py-5">
        <div className="flex max-w-[min(560px,92%)] flex-col gap-1.5 rounded-2xl rounded-br-sm bg-telegram-soft px-4 py-3">
          <p className="flex items-center gap-1.5 text-xs font-bold text-telegram-fg">
            <Bot className="size-3.5" aria-hidden />
            {t("tg.fromBot")}
          </p>
          {preview.reply_to ? (
            <div className="border-l-2 border-telegram pl-2.5 text-sm">
              <p className="flex items-center gap-1 font-medium text-telegram-fg">
                <CornerUpLeft className="size-3" aria-hidden />
                {preview.reply_to.sender ? t("tg.replyTo", { sender: preview.reply_to.sender }) : t("tg.replyToUnknown")}
              </p>
              <p className="selectable line-clamp-2 break-words text-fg-muted">{preview.reply_to.excerpt}</p>
            </div>
          ) : null}
          <p className="selectable text-[14px] leading-[1.6] break-words whitespace-pre-wrap text-fg">{preview.text}</p>
        </div>
        <p className="text-xs text-fg-subtle tabular">{tn("tg.chars", preview.text.length)}</p>
      </div>
      <p className="border-t border-border px-5 py-2.5 text-sm text-fg-subtle">{t("tg.exact")}</p>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Email
// ---------------------------------------------------------------------------------------------

function addr(a: MailAddress): string {
  return a.name ? `${a.name} <${a.email}>` : a.email;
}

function AddressList({ list }: { list: MailAddress[] }) {
  return (
    <span className="flex min-w-0 flex-wrap gap-x-1 gap-y-0.5">
      {list.map((a, i) => (
        <span key={`${a.email}-${i}`} className="min-w-0" title={addr(a)}>
          {a.name ? (
            <>
              <span className="font-medium text-fg">{a.name}</span> <span className="text-fg-subtle">&lt;{a.email}&gt;</span>
            </>
          ) : (
            <span className="font-medium text-fg">{a.email}</span>
          )}
          {i < list.length - 1 ? <span className="text-fg-subtle">,</span> : null}
        </span>
      ))}
    </span>
  );
}

/** Text body: quoted lines (">") and the reply header are styled like a mail client. */
function TextBody({ text }: { text: string }) {
  const blocks = useMemo(() => {
    const lines = text.split("\n");
    const out: { quote: boolean; lines: string[] }[] = [];
    for (const line of lines) {
      const quote = line.startsWith(">");
      const last = out[out.length - 1];
      if (last && last.quote === quote) last.lines.push(line);
      else out.push({ quote, lines: [line] });
    }
    return out;
  }, [text]);
  return (
    <div className="selectable text-[14px] leading-[1.6] break-words whitespace-pre-wrap text-fg">
      {blocks.map((b, i) =>
        b.quote ? (
          <blockquote key={i} className="my-1 border-l-2 border-border-strong pl-3 text-fg-subtle">
            {b.lines.map((l) => l.replace(/^>\s?/, "")).join("\n")}
          </blockquote>
        ) : (
          <span key={i}>{b.lines.join("\n")}{i < blocks.length - 1 ? "\n" : ""}</span>
        ),
      )}
    </div>
  );
}

/**
 * The HTML that will be sent (already sanitized by the backend), isolated in a sandboxed iframe:
 * no `allow-scripts` (nothing runs; same-origin is kept only to measure the height), no forms,
 * popups or top navigation, and a CSP that blocks every network load (only inline styles and
 * data: images). Link clicks are swallowed so the frame never navigates to a remote page.
 */
function HtmlBody({ html }: { html: string }) {
  const ref = useRef<HTMLIFrameElement>(null);
  const [height, setHeight] = useState(160);
  const doc = `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'"><style>body{margin:0;font:14px/1.6 system-ui,-apple-system,'Segoe UI',sans-serif;color:#1c232e;background:#fff;word-wrap:break-word}img{max-width:100%;height:auto}blockquote{border-left:2px solid #cdd3db;margin:4px 0;padding-left:12px;color:#5b6573}a{color:#0b6e79}</style></head><body>${html}</body></html>`;
  useEffect(() => {
    const frame = ref.current;
    if (!frame) return;
    const measure = () => {
      const d = frame.contentDocument;
      const h = d?.documentElement.scrollHeight;
      if (h) setHeight(Math.min(Math.max(h + 4, 80), 2000));
      // Preview only: following a link would load a remote page inside the frame.
      d?.addEventListener("click", (e) => {
        if ((e.target as Element | null)?.closest?.("a, area")) e.preventDefault();
      });
    };
    frame.addEventListener("load", measure);
    return () => frame.removeEventListener("load", measure);
  }, [html]);
  return (
    <iframe
      ref={ref}
      title="email"
      sandbox="allow-same-origin"
      srcDoc={doc}
      style={{ height }}
      className="w-full rounded-md border-0 bg-white"
    />
  );
}

export function EmailPreviewView({ preview }: { preview: EmailPreview }) {
  const { t, language } = useT();
  const rows: [string, MailAddress[]][] = [
    [t("email.to"), preview.to],
    [t("email.cc"), preview.cc],
    [t("email.bcc"), preview.bcc],
  ];
  const [showHtml, setShowHtml] = useState(true);
  return (
    <article className="overflow-hidden rounded-xl border border-border bg-surface shadow-xs">
      <header className="border-b border-border bg-surface-2 px-5 pt-4 pb-3.5">
        <div className="mb-2 flex flex-wrap items-center gap-2">
          <Badge tone={preview.mode === "draft" ? "neutral" : "primary"} size="sm">
            {t(`email.mode.${preview.mode}`)}
          </Badge>
          <span className="truncate text-xs text-fg-subtle">{preview.account_label}</span>
        </div>
        <h3 className="selectable font-sans text-lg font-semibold break-words text-fg">{preview.subject || <span className="text-fg-subtle italic">{t("email.noSubject")}</span>}</h3>
        {preview.original_subject && preview.mode !== "new" ? (
          <p className="mt-0.5 text-xs text-fg-subtle">
            {t("email.inReplyTo")} «{preview.original_subject}»
          </p>
        ) : null}
        <dl className="mt-3 grid grid-cols-[max-content_1fr] gap-x-3 gap-y-1 text-sm">
          <dt className="text-fg-subtle">{t("email.from")}</dt>
          <dd className="min-w-0 selectable">
            <AddressList list={[preview.from]} />
          </dd>
          {rows
            .filter(([, list]) => list.length > 0)
            .map(([label, list]) => (
              <div key={label} className="contents">
                <dt className="text-fg-subtle">{label}</dt>
                <dd className="min-w-0 selectable">
                  <AddressList list={list} />
                </dd>
              </div>
            ))}
          {preview.reply_to.length > 0 ? (
            <>
              <dt className="flex items-center gap-1 text-pending-fg" title={t("email.replyToHint")}>
                <CornerUpLeft className="size-3.5 shrink-0" aria-hidden />
                {t("email.replyTo")}
              </dt>
              <dd className="min-w-0">
                <span className="selectable">
                  <AddressList list={preview.reply_to} />
                </span>
                <span className="mt-0.5 block text-xs text-pending-fg">{t("email.replyToHint")}</span>
              </dd>
            </>
          ) : null}
        </dl>
      </header>
      <div className="px-5 py-4">
        {preview.body_html ? (
          <>
            <div className="mb-2 flex justify-end">
              <SegmentedControl
                size="sm"
                aria-label={t("email.format")}
                value={showHtml ? "html" : "text"}
                onValueChange={(v) => setShowHtml(v === "html")}
                options={[
                  { value: "html", label: "HTML" },
                  { value: "text", label: t("email.plainText") },
                ]}
              />
            </div>
            {showHtml ? <HtmlBody html={preview.body_html} /> : <TextBody text={preview.body_text} />}
          </>
        ) : (
          <TextBody text={preview.body_text} />
        )}
      </div>
      {preview.attachments.length > 0 ? (
        <footer className="flex flex-wrap gap-2 border-t border-border px-5 py-3">
          {preview.attachments.map((a) => (
            <span key={a.filename} className="inline-flex max-w-full items-center gap-2 rounded-md border border-border bg-surface-2 px-2.5 py-1.5 text-sm">
              <Paperclip className="size-3.5 shrink-0 text-fg-subtle" />
              <span className="truncate font-medium text-fg">{a.filename}</span>
              {a.size !== null ? <span className="shrink-0 text-xs text-fg-subtle">{formatBytes(a.size, language)}</span> : null}
            </span>
          ))}
        </footer>
      ) : null}
    </article>
  );
}

// ---------------------------------------------------------------------------------------------
// File
// ---------------------------------------------------------------------------------------------

export function FilePreviewView({ preview }: { preview: FilePreview }) {
  const { t, language } = useT();
  const [mode, setMode] = useLocalPref<"unified" | "split">("diffMode", "unified");
  const [wrap, setWrap] = useLocalPref<boolean>("diffWrap", false);
  const stats = useMemo(() => (preview.diff ? parseUnifiedDiff(preview.diff) : null), [preview.diff]);
  const slash = preview.path.lastIndexOf("/");
  const dir = slash >= 0 ? preview.path.slice(0, slash + 1) : "";
  const name = slash >= 0 ? preview.path.slice(slash + 1) : preview.path;

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-xl border border-border bg-surface px-4 py-3 shadow-xs">
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <Badge tone={preview.operation === "create" ? "success" : "pending"} size="sm">
              {preview.operation === "create" ? t("file.create") : t("file.overwrite")}
            </Badge>
            <span className="truncate text-xs text-fg-subtle">{preview.folder_label}</span>
          </div>
          <div className="selectable mt-1 truncate font-mono text-base" title={preview.path}>
            <span className="text-fg-subtle">{dir}</span>
            <span className="font-semibold text-fg">{name}</span>
          </div>
        </div>
        <div className="flex items-center gap-3 text-sm text-fg-subtle">
          {stats ? <DiffStat additions={stats.additions} deletions={stats.deletions} /> : null}
          <span className="flex items-center gap-1 tabular">
            {preview.old_size !== null ? (
              <>
                {formatBytes(preview.old_size, language)}
                <ArrowRight className="size-3" />
              </>
            ) : null}
            {formatBytes(preview.new_size, language)}
          </span>
        </div>
      </div>

      {preview.is_binary || preview.diff === null ? (
        <div className="flex items-center gap-3 rounded-xl border border-border bg-surface-2 px-4 py-6 text-base text-fg-muted">
          <FileWarning className="size-5 text-fg-subtle" />
          {t("file.binary")}
        </div>
      ) : (
        <div className="flex flex-col gap-2">
          <div className="flex items-center gap-2">
            <span className="text-sm font-medium text-fg-muted">{t("file.changes")}</span>
            <div className="ml-auto flex items-center gap-1">
              <IconButton size="sm" label={wrap ? t("file.noWrap") : t("file.wrap")} icon={<WrapText />} variant={wrap ? "secondary" : "ghost"} onClick={() => setWrap(!wrap)} />
              <SegmentedControl
                size="sm"
                aria-label={t("file.viewMode")}
                value={mode}
                onValueChange={setMode}
                options={[
                  { value: "unified", label: t("file.unified"), icon: <Rows3 /> },
                  { value: "split", label: t("file.split"), icon: <Columns2 /> },
                ]}
              />
            </div>
          </div>
          <DiffView diff={preview.diff} mode={mode} wrap={wrap} />
          {preview.truncated ? <p className="text-sm text-fg-subtle">{t("file.truncated")}</p> : null}
        </div>
      )}
    </div>
  );
}

// ---------------------------------------------------------------------------------------------
// Operation (move, delete, mkdir, flags…)
// ---------------------------------------------------------------------------------------------

export function OperationPreviewView({ preview }: { preview: OperationPreview }) {
  const { t, tn } = useT();
  const permanent = preview.destructive_permanent;
  return (
    <div
      className={cn(
        "overflow-hidden rounded-xl border bg-surface shadow-xs",
        permanent ? "border-2 border-danger" : preview.destructive ? "border-danger/40" : "border-border",
      )}
    >
      <header
        className={cn(
          "flex items-center gap-2.5 border-b px-5 py-3",
          permanent ? "border-danger bg-danger text-white" : preview.destructive ? "border-danger/30 bg-danger-soft" : "border-border bg-surface-2",
        )}
      >
        {permanent ? (
          <AlertOctagon className="size-[18px] shrink-0" />
        ) : preview.destructive ? (
          <AlertTriangle className="size-4 shrink-0 text-danger-fg" />
        ) : null}
        <h3 className={cn("font-display text-md font-bold", permanent ? "text-white" : preview.destructive ? "text-danger-fg" : "text-fg")}>{preview.title}</h3>
        {permanent ? (
          <span className="ml-auto shrink-0 rounded-full bg-white/20 px-2 py-0.5 text-xs font-semibold tracking-wide uppercase">{t("operation.permanent")}</span>
        ) : preview.destructive ? (
          <Badge tone="danger" size="sm" className="ml-auto">
            {t("operation.destructive")}
          </Badge>
        ) : null}
      </header>
      {permanent ? <p className="border-b border-danger/30 bg-danger-soft px-5 py-2.5 text-sm font-medium text-danger-fg">{t("operation.permanentHint")}</p> : null}
      {preview.fields.length > 0 ? (
        <dl className="grid grid-cols-[max-content_1fr] gap-x-6 gap-y-2 px-5 py-4 text-base">
          {preview.fields.map((f, i) => (
            <div key={`${f.label}-${i}`} className="contents">
              <dt className="text-fg-subtle">{f.label}</dt>
              <dd className={cn("selectable min-w-0 break-words text-fg", f.mono && "font-mono text-sm leading-5")}>{f.value}</dd>
            </div>
          ))}
        </dl>
      ) : null}
      {preview.items.length > 0 ? (
        <div className="border-t border-border px-5 py-3">
          <div className="mb-2 text-xs font-semibold tracking-wide text-fg-subtle uppercase">{tn("operation.items", preview.items.length)}</div>
          <ul className="flex flex-col gap-1">
            {preview.items.map((item, i) => (
              <li key={i} className="selectable flex items-start gap-2 text-base text-fg">
                <span className={cn("mt-2 size-1.5 shrink-0 rounded-full", preview.destructive ? "bg-danger" : "bg-fg-faint")} />
                <span className="min-w-0 break-words">{item}</span>
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </div>
  );
}
