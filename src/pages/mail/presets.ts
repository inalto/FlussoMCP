import type { MailSecurity } from "@/lib/api/types";

export type PresetId = "gmail" | "icloud" | "yahoo" | "aruba" | "libero" | "fastmail" | "generic";

export interface MailPreset {
  id: PresetId;
  label: string;
  /** Monogram shown in the tile. */
  mark: string;
  /** Brand-neutral tint for the tile. */
  color: string;
  imap_host: string;
  imap_port: number;
  imap_security: MailSecurity;
  smtp_host: string;
  smtp_port: number;
  smtp_security: MailSecurity;
  /** The provider requires an app-specific password (2-step verification). */
  appPassword: boolean;
  /** Page where the user creates the app password. */
  appPasswordUrl: string | null;
}

// No Outlook / Microsoft 365 preset: Microsoft turned off password sign-in for IMAP and SMTP
// (OAuth only), and the mail backend supports passwords only. See `oauthOnlyHost`.
export const MAIL_PRESETS: MailPreset[] = [
  {
    id: "gmail",
    label: "Gmail",
    mark: "G",
    color: "#C2410C",
    imap_host: "imap.gmail.com",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.gmail.com",
    smtp_port: 465,
    smtp_security: "tls",
    appPassword: true,
    appPasswordUrl: "https://myaccount.google.com/apppasswords",
  },
  {
    id: "icloud",
    label: "iCloud",
    mark: "i",
    color: "#4F7CAC",
    imap_host: "imap.mail.me.com",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.mail.me.com",
    smtp_port: 587,
    smtp_security: "starttls",
    appPassword: true,
    appPasswordUrl: "https://account.apple.com/account/manage",
  },
  {
    id: "yahoo",
    label: "Yahoo",
    mark: "Y",
    color: "#7C5CC4",
    imap_host: "imap.mail.yahoo.com",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.mail.yahoo.com",
    smtp_port: 465,
    smtp_security: "tls",
    appPassword: true,
    appPasswordUrl: "https://login.yahoo.com/account/security",
  },
  {
    id: "aruba",
    label: "Aruba",
    mark: "A",
    color: "#D9480F",
    imap_host: "imaps.aruba.it",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtps.aruba.it",
    smtp_port: 465,
    smtp_security: "tls",
    appPassword: false,
    appPasswordUrl: null,
  },
  {
    id: "libero",
    label: "Libero",
    mark: "L",
    color: "#2F9E44",
    imap_host: "imapmail.libero.it",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.libero.it",
    smtp_port: 465,
    smtp_security: "tls",
    appPassword: false,
    appPasswordUrl: null,
  },
  {
    id: "fastmail",
    label: "Fastmail",
    mark: "F",
    color: "#0B6E79",
    imap_host: "imap.fastmail.com",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.fastmail.com",
    smtp_port: 465,
    smtp_security: "tls",
    appPassword: true,
    appPasswordUrl: "https://app.fastmail.com/settings/security/devicekeys",
  },
  {
    id: "generic",
    label: "Altro provider",
    mark: "@",
    color: "#6B7280",
    imap_host: "",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "",
    smtp_port: 587,
    smtp_security: "starttls",
    appPassword: false,
    appPasswordUrl: null,
  },
];

export const presetById = (id: PresetId): MailPreset => MAIL_PRESETS.find((p) => p.id === id) ?? MAIL_PRESETS[MAIL_PRESETS.length - 1];

/** Standard ports per security mode. */
export const IMAP_PORTS: Record<MailSecurity, number> = { tls: 993, starttls: 143, none: 143 };
export const SMTP_PORTS: Record<MailSecurity, number> = { tls: 465, starttls: 587, none: 25 };

/** Best-effort provider detection from the stored hosts (to show the right tile when editing). */
export function detectPreset(imapHost: string): PresetId {
  const host = imapHost.trim().toLowerCase();
  const found = MAIL_PRESETS.find((p) => p.id !== "generic" && p.imap_host === host);
  return found?.id ?? "generic";
}

/** Microsoft mail servers that accept only OAuth sign-in, which Flusso does not support yet. */
const OAUTH_ONLY_HOSTS = ["outlook.office365.com", "smtp.office365.com", "outlook.live.com", "imap-mail.outlook.com", "smtp-mail.outlook.com"];

export function oauthOnlyHost(host: string): boolean {
  const h = host.trim().toLowerCase().replace(/\.$/, "");
  return OAUTH_ONLY_HOSTS.includes(h);
}
