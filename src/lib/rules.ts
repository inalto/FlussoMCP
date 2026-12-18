import type { MessageKey } from "@/i18n";
import type { Action } from "@/lib/api/types";

/**
 * Auto-rules match on tool + API key + resource (account, folder or chat) only: they never look at
 * the arguments (recipients, paths, content). These helpers spell out that real breadth.
 */
const SCOPED_TOOLS = [
  "mail_send",
  "mail_reply",
  "mail_save_draft",
  "mail_move",
  "mail_set_flags",
  "mail_delete",
  "files_write",
  "files_mkdir",
  "files_move",
  "files_delete",
  "telegram_send_message",
] as const;
type ScopedTool = (typeof SCOPED_TOOLS)[number];

const RISKY_TOOLS = ["mail_send", "mail_reply", "mail_delete", "files_delete", "telegram_send_message"] as const;
type RiskyTool = (typeof RISKY_TOOLS)[number];

const isScoped = (tool: string): tool is ScopedTool => (SCOPED_TOOLS as readonly string[]).includes(tool);
const isRisky = (tool: string): tool is RiskyTool => (RISKY_TOOLS as readonly string[]).includes(tool);

/** What a rule for `tool` lets through, whatever the arguments ("a qualunque destinatario…"). */
export function ruleScopeKey(tool: string): MessageKey {
  return isScoped(tool) ? `rule.scope.${tool}` : "rule.scope.other";
}

/** Extra warning for rules that let the AI send mail or delete data unseen; null otherwise. */
export function ruleRiskKey(tool: string): MessageKey | null {
  return isRisky(tool) ? `rule.risk.${tool}` : null;
}

/** The action deletes data for good (no trash, no undo): styled and confirmed as such. */
export function isPermanentDelete(action: Pick<Action, "preview"> | null | undefined): boolean {
  return action?.preview?.type === "operation" && action.preview.destructive_permanent === true;
}
