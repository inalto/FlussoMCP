import { useCallback } from "react";
import { useLocalT } from "@/i18n";
import { useTags } from "@/lib/api/hooks";
import type { ApiKey, ApiKeyScopes, Selector } from "@/lib/api/types";
import { parseTs } from "@/lib/format";
import { messages } from "./messages";

export const DEFAULT_SCOPES: ApiKeyScopes = {
  tools: { mode: "all" },
  mail_accounts: { mode: "all" },
  folders: { mode: "all" },
  allow_execute: true,
  approval: "inherit",
};

export type KeyStatus = "active" | "revoked" | "expired";

export function keyStatus(key: ApiKey, now: number): KeyStatus {
  if (key.revoked_at) return "revoked";
  const exp = parseTs(key.expires_at);
  if (exp !== null && exp <= now) return "expired";
  return "active";
}

/** Whole days until expiry (rounded up), or null when it never expires. */
export function daysLeft(key: ApiKey, now: number): number | null {
  const exp = parseTs(key.expires_at);
  return exp === null ? null : Math.ceil((exp - now) / 86_400_000);
}

/** Human summary lines of the scopes of a key ("Tutti gli strumenti", "Email con tag lavoro"…). */
export function useScopeSummary() {
  const lt = useLocalT(messages);
  const { data: tags } = useTags();

  return useCallback(
    (scopes: ApiKeyScopes): { id: string; kind: "tools" | "mail" | "folders" | "exec" | "approval"; text: string }[] => {
      const names = (sel: Selector) =>
        sel.mode === "tags" ? sel.ids.map((id) => tags?.find((x) => x.id === id)?.name ?? "?").join(", ") : "";
      const line = (kind: "tools" | "mail" | "folders", sel: Selector) => {
        switch (sel.mode) {
          case "all":
            return lt(`scope.${kind}.all` as const);
          case "none":
            return kind === "tools" ? lt("scope.tools.all") : lt(`scope.${kind}.none` as "scope.mail.none");
          case "tags":
            return lt(`scope.${kind}.tags` as const, { names: names(sel) });
          case "only":
            return sel.ids.length === 1 ? lt(`scope.${kind}.one` as const) : lt(`scope.${kind}.only` as const, { count: sel.ids.length });
        }
      };
      return [
        { id: "tools", kind: "tools", text: line("tools", scopes.tools) },
        { id: "mail", kind: "mail", text: line("mail", scopes.mail_accounts) },
        { id: "folders", kind: "folders", text: line("folders", scopes.folders) },
        { id: "exec", kind: "exec", text: scopes.allow_execute ? lt("scope.canExecute") : lt("scope.readOnly") },
        ...(scopes.allow_execute ? [{ id: "approval", kind: "approval" as const, text: lt(`scope.approval.${scopes.approval}` as const) }] : []),
      ];
    },
    [lt, tags],
  );
}
