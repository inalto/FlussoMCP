/**
 * Pure helpers for the in-app update UI (sidebar affordance, update dialog, settings).
 * No React here, so `npm test` covers them with node's test runner.
 */
import type { UpdateStatus } from "@/lib/api/types";

/** Version the status is about (announced, downloading, failed install…), if any. */
export function offeredVersion(status: UpdateStatus | undefined | null): string | null {
  if (!status) return null;
  switch (status.state) {
    case "available":
    case "downloading":
    case "ready":
    case "installing":
    case "unsupported":
      return status.version;
    case "error":
      return status.version;
    default:
      return null;
  }
}

/** The update is being downloaded or installed: the dialog cannot be dismissed. */
export function isInstalling(status: UpdateStatus | undefined | null): boolean {
  return status?.state === "downloading" || status?.state === "ready" || status?.state === "installing";
}

/** States in which the shell shows the "update available" affordance. */
export function showsAffordance(status: UpdateStatus | undefined | null): boolean {
  return status?.state === "available" || status?.state === "unsupported" || isInstalling(status) || (status?.state === "error" && status.version !== null);
}

/**
 * What the palette's "Controlla aggiornamenti" does: show the dialog while a release is
 * announced or installing, otherwise check (also after a failed install, so a newer release
 * can be found).
 */
export function paletteOpensDialog(status: UpdateStatus | undefined | null): boolean {
  return status?.state === "available" || status?.state === "unsupported" || isInstalling(status);
}

/** Download progress in [0, 1], or null when the size is unknown. */
export function progressFraction(downloaded: number, total: number | null | undefined): number | null {
  if (!total || total <= 0 || !Number.isFinite(total)) return null;
  return Math.min(1, Math.max(0, downloaded / total));
}

/** Whole percent text ("42%"), or null when the size is unknown. */
export function progressPercent(downloaded: number, total: number | null | undefined): string | null {
  const f = progressFraction(downloaded, total);
  return f === null ? null : `${Math.floor(f * 100)}%`;
}

/** How long after the last key press the dialog waits before opening by itself. */
export const TYPING_QUIET_MS = 4000;
/** The same while the focus stays in a text field (a pause in typing, not the end of it). */
export const FIELD_QUIET_MS = 30_000;

/** An element that takes text input (where a dialog popping up would steal keystrokes). */
export function isTextEntry(el: { tagName?: string; isContentEditable?: boolean; type?: string } | null | undefined): boolean {
  if (!el?.tagName) return false;
  if (el.isContentEditable) return true;
  const tag = el.tagName.toUpperCase();
  if (tag === "TEXTAREA" || tag === "SELECT") return true;
  if (tag !== "INPUT") return false;
  return !["checkbox", "radio", "button", "submit", "reset", "range", "color", "file", "image", "hidden"].includes((el.type ?? "text").toLowerCase());
}

/**
 * Whether the user is in the middle of something the dialog would interrupt: a key pressed in
 * the last {@link TYPING_QUIET_MS}, or in the last {@link FIELD_QUIET_MS} while the focus is in
 * a text field. (A field left focused for long does not hold the dialog back for ever.)
 */
export function userIsBusy(activeElement: Parameters<typeof isTextEntry>[0], lastKeyAt: number, now: number): boolean {
  const idle = now - lastKeyAt;
  return idle < TYPING_QUIET_MS || (isTextEntry(activeElement) && idle < FIELD_QUIET_MS);
}

/**
 * Whether the update dialog opens by itself: once per announced version and run (after
 * "Più tardi" it does not come back), never over another modal dialog or the palette, nor while
 * the user is typing or working with the keyboard (`otherModalOpen` covers both).
 */
export function shouldAutoOpen(status: UpdateStatus | undefined | null, alreadyOpened: ReadonlySet<string>, otherModalOpen: boolean): boolean {
  if (otherModalOpen || !status) return false;
  if (status.state !== "available" && status.state !== "unsupported") return false;
  return !alreadyOpened.has(status.version);
}

// ---------------------------------------------------------------------------------------------
// Release notes: a safe "markdown-lite" rendering model (never raw HTML)
// ---------------------------------------------------------------------------------------------

export type InlinePart = { kind: "text" | "strong" | "code"; text: string };
export type NoteBlock = { kind: "heading"; parts: InlinePart[] } | { kind: "paragraph"; parts: InlinePart[] } | { kind: "list"; items: InlinePart[][] };

/** `**bold**` and `` `code` `` spans; everything else is text (links show as their text). */
export function parseInline(line: string): InlinePart[] {
  // [label](url) -> label: the URL is not clickable from release notes.
  const text = line.replace(/\[([^\]]+)\]\((?:[^)]+)\)/g, "$1").replace(/<[^>]*>/g, "");
  const parts: InlinePart[] = [];
  const re = /(\*\*([^*]+)\*\*|`([^`]+)`)/g;
  let last = 0;
  for (const m of text.matchAll(re)) {
    const at = m.index ?? 0;
    if (at > last) parts.push({ kind: "text", text: text.slice(last, at) });
    if (m[2] !== undefined) parts.push({ kind: "strong", text: m[2] });
    else parts.push({ kind: "code", text: m[3] });
    last = at + m[0].length;
  }
  if (last < text.length) parts.push({ kind: "text", text: text.slice(last) });
  return parts.filter((p) => p.text.length > 0);
}

/** Headings (`#`…), bullet lists (`-`, `*`, `+`, `1.`) and paragraphs. HTML tags are dropped. */
export function parseReleaseNotes(notes: string | null | undefined): NoteBlock[] {
  if (!notes) return [];
  const blocks: NoteBlock[] = [];
  let paragraph: string[] = [];
  let list: InlinePart[][] | null = null;
  const flushParagraph = () => {
    if (paragraph.length) blocks.push({ kind: "paragraph", parts: parseInline(paragraph.join(" ")) });
    paragraph = [];
  };
  const flushList = () => {
    if (list?.length) blocks.push({ kind: "list", items: list });
    list = null;
  };
  for (const raw of notes.replace(/\r\n?/g, "\n").split("\n")) {
    const line = raw.trim();
    if (!line) {
      flushParagraph();
      flushList();
      continue;
    }
    const heading = /^#{1,6}\s+(.*)$/.exec(line);
    const bullet = /^(?:[-*+]|\d+[.)])\s+(.*)$/.exec(line);
    if (heading) {
      flushParagraph();
      flushList();
      blocks.push({ kind: "heading", parts: parseInline(heading[1]) });
    } else if (bullet) {
      flushParagraph();
      list ??= [];
      list.push(parseInline(bullet[1]));
    } else if (/^(-{3,}|\*{3,}|_{3,})$/.test(line)) {
      flushParagraph();
      flushList();
    } else {
      flushList();
      paragraph.push(line);
    }
  }
  flushParagraph();
  flushList();
  return blocks.filter((b) => (b.kind === "list" ? b.items.length > 0 : b.parts.length > 0));
}
