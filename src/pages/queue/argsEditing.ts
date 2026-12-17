/**
 * Helpers to edit action arguments with a form appropriate to the tool, while writing values
 * back in the same shape the AI sent them (array vs comma string, key names), so the backend
 * validates them exactly like the original call.
 */
import type { JsonValue } from "@/lib/api/types";

export type JsonObject = { [key: string]: JsonValue };

export function isObject(v: JsonValue | undefined | null): v is JsonObject {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

export type EditorKind = "email" | "file" | "json";

const BODY_KEYS = ["body", "body_text", "text"] as const;

export function bodyKey(args: JsonObject): string | null {
  return BODY_KEYS.find((k) => typeof args[k] === "string") ?? null;
}

export function editorKind(tool: string, args: JsonValue): EditorKind {
  if (!isObject(args)) return "json";
  if ((tool === "mail_send" || tool === "mail_save_draft" || tool === "mail_reply") && bodyKey(args)) return "email";
  if (tool === "files_write" && typeof args.content === "string" && typeof args.path === "string") return "file";
  return "json";
}

/** Addresses of a field as an editable comma-separated string. */
export function addressesToText(v: JsonValue | undefined): string {
  if (typeof v === "string") return v;
  if (Array.isArray(v)) {
    return v
      .map((x) => (typeof x === "string" ? x : isObject(x) ? (typeof x.name === "string" && x.name ? `${x.name} <${String(x.email ?? "")}>` : String(x.email ?? "")) : ""))
      .filter(Boolean)
      .join(", ");
  }
  return "";
}

/** Writes edited addresses back using the original representation. */
export function textToAddresses(text: string, original: JsonValue | undefined): JsonValue {
  const parts = text
    .split(/[,;\n]/)
    .map((s) => s.trim())
    .filter(Boolean);
  if (typeof original === "string") return parts.join(", ");
  if (Array.isArray(original) && original.some((x) => isObject(x))) {
    return parts.map((p) => {
      const m = /^(.*)<([^>]+)>$/.exec(p);
      const entry: JsonObject = m ? { name: m[1].trim(), email: m[2].trim() } : { email: p };
      return entry;
    });
  }
  return parts;
}

const EMAIL_RE = /^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/;

/** Returns the invalid entries of an address list (for inline validation). */
export function invalidAddresses(text: string): string[] {
  return text
    .split(/[,;\n]/)
    .map((s) => s.trim())
    .filter(Boolean)
    .map((p) => {
      const m = /<([^>]+)>$/.exec(p);
      return m ? m[1].trim() : p;
    })
    .filter((e) => !EMAIL_RE.test(e));
}

/** Top-level keys whose value changed between two argument objects. */
export function changedKeys(before: JsonValue, after: JsonValue): string[] {
  if (!isObject(before) || !isObject(after)) return JSON.stringify(before) === JSON.stringify(after) ? [] : ["*"];
  const keys = new Set([...Object.keys(before), ...Object.keys(after)]);
  return [...keys].filter((k) => JSON.stringify(before[k] ?? null) !== JSON.stringify(after[k] ?? null));
}
