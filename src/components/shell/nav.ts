import {
  Activity,
  FolderTree,
  Inbox,
  KeyRound,
  Mail,
  ScrollText,
  Send,
  Settings,
  Tags,
  Wrench,
  type LucideIcon,
} from "lucide-react";
import type { MessageKey } from "@/i18n";
import type { PageId } from "@/lib/router";

export interface NavItem {
  page: PageId;
  label: MessageKey;
  icon: LucideIcon;
  /** Shortcut digit (Ctrl/Cmd + n). The digits 1-9 follow the sidebar; Telegram, added later, has 0. */
  digit: number;
}

export interface NavGroup {
  label: MessageKey | null;
  items: NavItem[];
}

export const NAV_GROUPS: NavGroup[] = [
  {
    label: null,
    items: [
      { page: "queue", label: "nav.queue", icon: Inbox, digit: 1 },
      { page: "activity", label: "nav.activity", icon: Activity, digit: 2 },
    ],
  },
  {
    label: "nav.group.resources",
    items: [
      { page: "mail", label: "nav.mail", icon: Mail, digit: 3 },
      { page: "folders", label: "nav.folders", icon: FolderTree, digit: 4 },
      { page: "telegram", label: "nav.telegram", icon: Send, digit: 0 },
    ],
  },
  {
    label: "nav.group.control",
    items: [
      { page: "tools", label: "nav.tools", icon: Wrench, digit: 5 },
      { page: "guidelines", label: "nav.guidelines", icon: ScrollText, digit: 6 },
      { page: "tags", label: "nav.tags", icon: Tags, digit: 7 },
    ],
  },
  {
    label: "nav.group.connection",
    items: [{ page: "keys", label: "nav.keys", icon: KeyRound, digit: 8 }],
  },
];

export const SETTINGS_ITEM: NavItem = { page: "settings", label: "nav.settings", icon: Settings, digit: 9 };

export const ALL_NAV_ITEMS: NavItem[] = [...NAV_GROUPS.flatMap((g) => g.items), SETTINGS_ITEM];
