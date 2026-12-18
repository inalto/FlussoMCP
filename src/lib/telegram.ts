/**
 * Pure helpers for the Telegram integration (no React, no runtime imports: unit-tested with
 * node). Shared by the Telegram page, the sidebar and the key wizard.
 */
import type { TelegramChat, TelegramConnection, TelegramScope, TelegramStatus } from "@/lib/api/types";

export type ConnectionTone = "success" | "pending" | "danger" | "neutral";

/** Colour of the status dot for a connection state. */
export function connectionTone(connection: TelegramConnection | undefined | null): ConnectionTone {
  switch (connection?.state) {
    case "online":
      return "success";
    case "connecting":
    case "offline":
      return "pending";
    case "unauthorized":
    case "conflict":
      return "danger";
    default:
      return "neutral";
  }
}

/** A bot token is saved (whatever the state of the connection). */
export function isConfigured(status: TelegramStatus | undefined | null): boolean {
  return !!status && status.connection.state !== "not_configured";
}

/** The connection needs the user: the sidebar shows a red dot. */
export function needsAttention(status: TelegramStatus | undefined | null): boolean {
  const s = status?.connection.state;
  return s === "unauthorized" || s === "conflict";
}

/** New approvers can be linked only while the bot is online. */
export function canLink(status: TelegramStatus | undefined | null): boolean {
  return status?.connection.state === "online" && status.approvers < MAX_APPROVERS;
}

export const MAX_APPROVERS = 5;

export type BannerKind = "review" | "unauthorized" | "other_consumer" | "webhook" | "offline" | "disabled" | "stopped" | "no_approvers";

/**
 * The one banner shown at the top of the Telegram page, most urgent first. `review` (after an
 * import or a restore) wins over `disabled`, because it explains why the bot is off.
 */
export function bannerOf(status: TelegramStatus | undefined | null): BannerKind | null {
  if (!status) return null;
  const c = status.connection;
  if (c.state === "not_configured") return null;
  if (c.state === "unauthorized") return "unauthorized";
  if (c.state === "conflict") return c.reason === "webhook" ? "webhook" : "other_consumer";
  if (status.needs_review) return "review";
  if (c.state === "offline") return "offline";
  if (c.state === "disabled") return "disabled";
  if (c.state === "stopped") return "stopped";
  if (status.approvers === 0) return "no_approvers";
  return null;
}

/** Whole seconds until `at` (never negative); null when there is no instant. */
export function secondsUntil(at: string | null | undefined, now: number): number | null {
  if (!at) return null;
  const ms = Date.parse(at);
  if (Number.isNaN(ms)) return null;
  return Math.max(0, Math.ceil((ms - now) / 1000));
}

/** "9:05" from seconds. */
export function formatMinSec(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/**
 * Ids of the chats whose name is also the name of another chat (case and surrounding spaces
 * ignored): a name is chosen by whoever is on the other side, so the page marks the twins and
 * shows what tells them apart (username, Telegram id).
 */
export function duplicateTitles(chats: Pick<TelegramChat, "id" | "title">[]): Set<string> {
  const byTitle = new Map<string, string[]>();
  for (const c of chats) {
    const key = c.title.trim().toLocaleLowerCase();
    byTitle.set(key, [...(byTitle.get(key) ?? []), c.id]);
  }
  return new Set([...byTitle.values()].filter((ids) => ids.length > 1).flat());
}

/** The link code in two groups ("ABCD 2345"): easier to read aloud and to type on a phone. */
export function formatLinkCode(code: string): string {
  const clean = code.replace(/[\s-]/g, "").toUpperCase();
  return clean.replace(/(.{4})(?=.)/g, "$1 ");
}

/** What the user types in the chat when the deep link cannot be opened. */
export function startCommand(code: string): string {
  return `/start ${code.replace(/[\s-]/g, "").toUpperCase()}`;
}

/** Shape of a BotFather token: `<bot id>:<35-ish url-safe characters>`. */
const TOKEN_RE = /^\d{5,20}:[A-Za-z0-9_-]{30,}$/;

export type TokenProblem = "empty" | "spaces" | "shape";

/** Local check before calling the backend; null = plausible. Never logs or returns the token. */
export function tokenProblem(input: string): TokenProblem | null {
  const token = input.trim();
  if (!token) return "empty";
  if (/\s/.test(token)) return "spaces";
  return TOKEN_RE.test(token) ? null : "shape";
}

export type TelegramScopeKind = "none" | "read" | "send" | "read_send";

/** What a key may do on Telegram. Without chats, or without any permission, it sees no tool. */
export function telegramScopeKind(scope: TelegramScope | undefined | null): TelegramScopeKind {
  if (!scope || scope.chats.mode === "none") return "none";
  if (scope.read && scope.send) return "read_send";
  if (scope.read) return "read";
  if (scope.send) return "send";
  return "none";
}

/** A Telegram block of the key wizard that grants chats but no permission (or the reverse). */
export function telegramScopeIncomplete(scope: TelegramScope): boolean {
  return scope.chats.mode !== "none" && !scope.read && !scope.send;
}

/** Chats in the order of the page: most recent message first, then by title. */
export function sortChats<T extends Pick<TelegramChat, "title" | "last_message_at">>(chats: T[]): T[] {
  return [...chats].sort((a, b) => {
    const x = a.last_message_at ?? "";
    const y = b.last_message_at ?? "";
    if (x !== y) return y.localeCompare(x);
    return a.title.localeCompare(b.title);
  });
}

/** Two letters for the avatar of a chat or a person ("Famiglia Rossi" -> "FR"). */
export function initials(name: string): string {
  const words = name
    .replace(/[^\p{L}\p{N}\s]/gu, " ")
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (words.length === 0) return "?";
  const first = [...words[0]][0] ?? "";
  const second = words.length > 1 ? ([...words[words.length - 1]][0] ?? "") : ([...words[0]][1] ?? "");
  return (first + second).toUpperCase();
}
