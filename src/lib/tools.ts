/**
 * Presentation metadata of MCP tools (icon, family, human label). Shared by Queue, Activity
 * and Tools pages so a tool always looks the same.
 */
import {
  CircleHelp,
  FilePen,
  FileSearch,
  FileText,
  Flag,
  FolderInput,
  FolderOpen,
  FolderPlus,
  FolderTree,
  Inbox,
  ListChecks,
  Mail,
  MailOpen,
  MailSearch,
  Reply,
  ScrollText,
  Send,
  Trash2,
  XCircle,
  NotebookPen,
  type LucideIcon,
} from "lucide-react";
import type { MessageKey } from "@/i18n";

export type ToolFamily = "email" | "file" | "system" | "other";

export interface ToolMeta {
  icon: LucideIcon;
  family: ToolFamily;
  /** i18n key of the short human label ("Invia email"). */
  label: MessageKey | null;
  destructive: boolean;
}

const META: Record<string, Omit<ToolMeta, "family"> & { family?: ToolFamily }> = {
  mail_list_accounts: { icon: Inbox, label: "tool.mail_list_accounts", destructive: false },
  mail_list_folders: { icon: FolderTree, label: "tool.mail_list_folders", destructive: false },
  mail_search: { icon: MailSearch, label: "tool.mail_search", destructive: false },
  mail_read: { icon: MailOpen, label: "tool.mail_read", destructive: false },
  mail_send: { icon: Send, label: "tool.mail_send", destructive: false },
  mail_reply: { icon: Reply, label: "tool.mail_reply", destructive: false },
  mail_save_draft: { icon: NotebookPen, label: "tool.mail_save_draft", destructive: false },
  mail_move: { icon: FolderInput, label: "tool.mail_move", destructive: false },
  mail_set_flags: { icon: Flag, label: "tool.mail_set_flags", destructive: false },
  mail_delete: { icon: Trash2, label: "tool.mail_delete", destructive: true },
  files_list_roots: { icon: FolderTree, label: "tool.files_list_roots", destructive: false },
  files_list: { icon: FolderOpen, label: "tool.files_list", destructive: false },
  files_read: { icon: FileText, label: "tool.files_read", destructive: false },
  files_search: { icon: FileSearch, label: "tool.files_search", destructive: false },
  files_write: { icon: FilePen, label: "tool.files_write", destructive: false },
  files_mkdir: { icon: FolderPlus, label: "tool.files_mkdir", destructive: false },
  files_move: { icon: FolderInput, label: "tool.files_move", destructive: false },
  files_delete: { icon: Trash2, label: "tool.files_delete", destructive: true },
  flusso_guidelines: { icon: ScrollText, label: "tool.flusso_guidelines", destructive: false },
  flusso_action_status: { icon: ListChecks, label: "tool.flusso_action_status", destructive: false },
  flusso_pending_actions: { icon: ListChecks, label: "tool.flusso_pending_actions", destructive: false },
  flusso_cancel_action: { icon: XCircle, label: "tool.flusso_cancel_action", destructive: false },
};

export function toolMeta(tool: string | null | undefined): ToolMeta {
  const name = tool ?? "";
  const family: ToolFamily = name.startsWith("mail_") ? "email" : name.startsWith("files_") ? "file" : name.startsWith("flusso_") ? "system" : "other";
  const m = META[name];
  if (!m) return { icon: family === "email" ? Mail : family === "file" ? FileText : CircleHelp, family, label: null, destructive: /delete|remove/.test(name) };
  return { family, ...m };
}

/** Tailwind classes for the icon tile of a tool family. */
export function familyTileClass(family: ToolFamily, destructive = false): string {
  if (destructive) return "bg-danger-soft text-danger-fg";
  switch (family) {
    case "email":
      return "bg-primary-soft text-primary-soft-fg";
    case "file":
      return "bg-info-soft text-info-fg";
    case "system":
      return "bg-neutral-soft text-neutral-fg";
    default:
      return "bg-neutral-soft text-neutral-fg";
  }
}
