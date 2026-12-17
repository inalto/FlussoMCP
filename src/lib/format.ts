import type { Language } from "@/lib/api/types";

const localeOf = (language: Language) => (language === "it" ? "it-IT" : "en-GB");

const rtfCache = new Map<string, Intl.RelativeTimeFormat>();
function rtf(language: Language): Intl.RelativeTimeFormat {
  let f = rtfCache.get(language);
  if (!f) {
    f = new Intl.RelativeTimeFormat(localeOf(language), { numeric: "auto", style: "long" });
    rtfCache.set(language, f);
  }
  return f;
}

export function parseTs(ts: string | null | undefined): number | null {
  if (!ts) return null;
  const n = Date.parse(ts);
  return Number.isNaN(n) ? null : n;
}

/** "adesso", "3 minuti fa", "tra 2 ore", "ieri"… relative to `now` (ms). */
export function formatRelative(ts: string | null | undefined, now: number, language: Language): string {
  const t = parseTs(ts);
  if (t === null) return "";
  const diff = t - now;
  const abs = Math.abs(diff);
  const sec = Math.round(diff / 1000);
  if (abs < 45_000) return language === "it" ? (diff <= 0 ? "adesso" : "tra pochi secondi") : diff <= 0 ? "just now" : "in a few seconds";
  const min = Math.round(sec / 60);
  if (Math.abs(min) < 60) return rtf(language).format(min, "minute");
  const hours = Math.round(min / 60);
  if (Math.abs(hours) < 24) return rtf(language).format(hours, "hour");
  const days = Math.round(hours / 24);
  if (Math.abs(days) < 7) return rtf(language).format(days, "day");
  return formatDate(ts, language);
}

/** Compact relative time for dense lists: "ora", "5 min", "3 h", "2 g", or a short date. */
export function formatRelativeShort(ts: string | null | undefined, now: number, language: Language): string {
  const t = parseTs(ts);
  if (t === null) return "";
  const abs = Math.abs(now - t);
  if (abs < 60_000) return language === "it" ? "ora" : "now";
  const min = Math.floor(abs / 60_000);
  if (min < 60) return `${min} min`;
  const hours = Math.floor(min / 60);
  if (hours < 24) return `${hours} h`;
  const days = Math.floor(hours / 24);
  if (days < 7) return language === "it" ? `${days} g` : `${days} d`;
  return new Intl.DateTimeFormat(localeOf(language), { day: "numeric", month: "short" }).format(t);
}

export function formatDate(ts: string | null | undefined, language: Language): string {
  const t = parseTs(ts);
  if (t === null) return "";
  return new Intl.DateTimeFormat(localeOf(language), { day: "numeric", month: "short", year: "numeric" }).format(t);
}

export function formatDateTime(ts: string | null | undefined, language: Language): string {
  const t = parseTs(ts);
  if (t === null) return "";
  return new Intl.DateTimeFormat(localeOf(language), {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  }).format(t);
}

export function formatTime(ts: string | null | undefined, language: Language): string {
  const t = parseTs(ts);
  if (t === null) return "";
  return new Intl.DateTimeFormat(localeOf(language), { hour: "2-digit", minute: "2-digit" }).format(t);
}

/** "12:05" or "1:02:03" countdown from milliseconds. */
export function formatCountdown(ms: number): string {
  const total = Math.max(0, Math.ceil(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => n.toString().padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

export function formatBytes(bytes: number | null | undefined, language: Language): string {
  if (bytes === null || bytes === undefined) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const digits = unit === 0 || value >= 100 ? 0 : 1;
  return `${new Intl.NumberFormat(localeOf(language), { maximumFractionDigits: digits }).format(value)} ${units[unit]}`;
}

export function formatNumber(n: number, language: Language): string {
  return new Intl.NumberFormat(localeOf(language)).format(n);
}

export function formatDuration(ms: number | null | undefined, language: Language): string {
  if (ms === null || ms === undefined) return "";
  if (ms < 1000) return `${ms} ms`;
  return `${new Intl.NumberFormat(localeOf(language), { maximumFractionDigits: 1 }).format(ms / 1000)} s`;
}

/** Pretty JSON for display. */
export function prettyJson(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2) ?? "null";
  } catch {
    return String(value);
  }
}
