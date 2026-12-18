/**
 * In-memory implementation of every command in commands.ts, used outside Tauri
 * (`npm run dev` in a browser). It behaves like the real backend closely enough to develop
 * and review the UI: approvals execute after a short delay, events are emitted, auto-approve
 * expires, and a new pending action arrives every so often so the queue feels alive.
 */
import type {
  AppEvents,
  CommandArgs,
  CommandName,
  CommandResult,
  Commands,
  EventName,
  EventPayload,
} from "./commands";
import type {
  Action,
  ActionCounts,
  ActionPreview,
  ActivityEntry,
  ActivityFilter,
  ApiKey,
  AutoRule,
  BackupInfo,
  Category,
  ConnectionTestResult,
  EmailPreview,
  Folder,
  Guideline,
  ImportCounts,
  JsonValue,
  MailAccount,
  MailAccountInput,
  MailAddress,
  MailSecurity,
  Page,
  ServerStatus,
  Settings,
  Tag,
  TagTargetKind,
  TagWithUsage,
  TelegramApprover,
  TelegramChat,
  TelegramConnection,
  TelegramLink,
  TelegramMessage,
  TelegramStatus,
  ToolInfo,
  UpdateStatus,
} from "./types";
import {
  ACC_WORK,
  OLD_FILES,
  TG_BOT,
  TG_CHAT_FAMILY,
  TG_CHAT_SITE,
  emailPreview,
  incomingAction,
  iso,
  mockId,
  seedActions,
  seedActivity,
  seedApiKeys,
  seedAutoRules,
  seedCategories,
  seedFolders,
  seedGuidelines,
  seedMailAccounts,
  seedSettings,
  seedTags,
  seedTelegramActions,
  seedTelegramActivity,
  seedTelegramApprovers,
  seedTelegramChats,
  seedTelegramMessages,
  seedTools,
  telegramSummary,
  unifiedDiff,
} from "./mockData";

// ---------------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------------

interface MockState {
  settings: Settings;
  tags: Tag[];
  mailAccounts: MailAccount[];
  categories: Category[];
  folders: Folder[];
  apiKeys: ApiKey[];
  tools: ToolInfo[];
  rules: AutoRule[];
  guidelines: Guideline[];
  actions: Action[];
  activity: ActivityEntry[];
  backups: BackupInfo[];
  pendingRestore: string | null;
  serverStartedAt: string;
  incomingIndex: number;
}

/** `?telegram=<scenario>` (see the simulated bot at the end of this file). */
const telegramScenario: string = (typeof window !== "undefined" && new URLSearchParams(window.location.search).get("telegram")) || "ready";
/** Scenarios that start without a bot: nothing about Telegram is in the queue or in the log. */
const telegramBlank = telegramScenario === "empty";

function createState(): MockState {
  const telegramActions = telegramBlank ? [] : seedTelegramActions();
  const actions = [...seedActions(), ...telegramActions];
  const now = Date.now();
  const settings = seedSettings();
  if (telegramScenario === "disabled" || telegramScenario === "review") settings.telegram.enabled = false;
  const apiKeys = seedApiKeys();
  if (telegramBlank) for (const k of apiKeys) k.scopes.telegram = { chats: { mode: "none" }, read: false, send: false };
  return {
    settings,
    tags: seedTags(),
    mailAccounts: seedMailAccounts(),
    categories: seedCategories(),
    folders: seedFolders(),
    apiKeys,
    tools: seedTools(),
    rules: seedAutoRules(),
    guidelines: seedGuidelines(),
    actions,
    // Actions decided from Telegram get their own rows (with origin and actor), not the generic ones.
    activity: [...seedActivity(actions.filter((a) => !a.decided_by?.startsWith("telegram:"))), ...(telegramBlank ? [] : seedTelegramActivity(telegramActions))].sort((x, y) =>
      y.ts.localeCompare(x.ts),
    ),
    backups: [0, 1, 2, 3].map((d) => {
      const at = new Date(now - d * 86_400_000 - 3_600_000 * 9);
      const stamp = at.toISOString().replace(/[-:]/g, "").replace("T", "-").slice(0, 15);
      return { file_name: `flusso-${stamp}.db`, size_bytes: 412_000 + d * 3_100, created_at: at.toISOString(), safety_copy: false };
    }),
    pendingRestore: null,
    serverStartedAt: iso(2 * 86_400_000),
    incomingIndex: 0,
  };
}

const state: MockState = createState();

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

function fail(code: string, message: string): never {
  throw { code, message };
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));
const clone = <T>(v: T): T => structuredClone(v);
const nowIso = () => new Date().toISOString();

function findOr404<T extends { id: string }>(list: T[], id: string, what: string): T {
  const item = list.find((x) => x.id === id);
  if (!item) fail("not_found", `${what} non trovato`);
  return item;
}

function paginate<T>(items: T[], limit?: number | null, offset?: number | null): Page<T> {
  const l = Math.min(Math.max(limit ?? 50, 1), 500);
  const o = Math.max(offset ?? 0, 0);
  return { items: clone(items.slice(o, o + l)), total: items.length, limit: l, offset: o };
}

function isAutoApproveActive(): boolean {
  const until = state.settings.approval.auto_all_until;
  if (!until) return false;
  if (until === "forever") return true;
  return Date.parse(until) > Date.now();
}

// ---------------------------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------------------------

type AnyHandler = (payload: unknown) => void;
const listeners = new Map<EventName, Set<AnyHandler>>();

function emit<E extends EventName>(name: E, payload: AppEvents[E]): void {
  const set = listeners.get(name);
  if (!set) return;
  for (const h of set) {
    try {
      h(clone(payload));
    } catch (e) {
      console.error(e);
    }
  }
}

export function mockListen<E extends EventName>(name: E, handler: (payload: EventPayload<E>) => void): () => void {
  let set = listeners.get(name);
  if (!set) {
    set = new Set();
    listeners.set(name, set);
  }
  const h = handler as AnyHandler;
  set.add(h);
  return () => set.delete(h);
}

function counts(): ActionCounts {
  const c: ActionCounts = { pending: 0, approved: 0, executing: 0, done: 0, failed: 0, rejected: 0, expired: 0, cancelled: 0 };
  for (const a of state.actions) c[a.status] += 1;
  return c;
}

const emitQueue = () => emit("queue-changed", counts());

function serverStatus(): ServerStatus {
  const host = state.settings.server.bind_lan ? "0.0.0.0" : "127.0.0.1";
  return {
    state: "running",
    paused: state.settings.server.paused,
    host,
    port: state.settings.server.port,
    url: `http://127.0.0.1:${state.settings.server.port}/mcp`,
    error: null,
    started_at: state.serverStartedAt,
  };
}

function logActivity(entry: Omit<ActivityEntry, "id" | "ts" | "origin" | "actor"> & Partial<Pick<ActivityEntry, "origin" | "actor">>): void {
  const full: ActivityEntry = { id: mockId(), ts: nowIso(), origin: null, actor: null, ...entry };
  state.activity.unshift(full);
  emit("activity-added", full);
}

// ---------------------------------------------------------------------------------------------
// Action previews and execution
// ---------------------------------------------------------------------------------------------

function asObject(v: JsonValue): Record<string, JsonValue> {
  if (typeof v !== "object" || v === null || Array.isArray(v)) fail("invalid_input", "Gli argomenti devono essere un oggetto JSON");
  return v;
}

function str(v: JsonValue | undefined): string {
  return typeof v === "string" ? v : "";
}

function addresses(v: JsonValue | undefined): MailAddress[] {
  const list = Array.isArray(v) ? v : typeof v === "string" && v.trim() ? v.split(",") : [];
  return list
    .map((x) => (typeof x === "string" ? x.trim() : typeof x === "object" && x && !Array.isArray(x) ? str(x.email) : ""))
    .filter(Boolean)
    .map((email) => ({ email }));
}

const EMAIL_RE = /^[^\s@]+@[^\s@]+\.[^\s@]+$/;

function buildPreview(action: Action, args: JsonValue): { summary: string; preview: ActionPreview | null } {
  const a = asObject(args);
  const tool = action.tool;
  if (tool === "mail_send" || tool === "mail_save_draft" || tool === "mail_reply") {
    const prev = action.preview?.type === "email" ? action.preview : null;
    const body = str(a.body);
    const to = tool === "mail_reply" && !a.to ? (prev?.to ?? []) : addresses(a.to);
    if (tool !== "mail_reply" && to.length === 0 && tool === "mail_send") fail("invalid_input", "Serve almeno un destinatario");
    for (const addr of [...to, ...addresses(a.cc), ...addresses(a.bcc)]) {
      if (!EMAIL_RE.test(addr.email)) fail("invalid_input", `Indirizzo non valido: ${addr.email}`);
    }
    const subject = tool === "mail_reply" ? (prev?.subject ?? "") : str(a.subject);
    if (!subject.trim()) fail("invalid_input", "L'oggetto non può essere vuoto");
    const quoteIdx = prev?.body_text.indexOf("\nIl giorno ") ?? -1;
    const quote = tool === "mail_reply" && prev && quoteIdx >= 0 ? prev.body_text.slice(quoteIdx) : "";
    const preview: EmailPreview = emailPreview({
      ...(prev ?? {}),
      to,
      cc: tool === "mail_reply" ? (prev?.cc ?? []) : addresses(a.cc),
      bcc: tool === "mail_reply" ? (prev?.bcc ?? []) : addresses(a.bcc),
      reply_to: tool === "mail_reply" ? (prev?.reply_to ?? []) : addresses(a.reply_to),
      subject,
      body_text: quote ? `${body}\n${quote}` : body,
    });
    const first = to[0]?.email ?? "";
    const summary =
      tool === "mail_send"
        ? `Invia «${subject}» a ${first}${to.length > 1 ? ` e altri ${to.length - 1}` : ""}`
        : tool === "mail_save_draft"
          ? `Salva bozza «${subject}»`
          : action.summary;
    return { summary, preview };
  }
  if (tool === "files_write") {
    const path = str(a.path).trim();
    if (!path) fail("invalid_input", "Il percorso non può essere vuoto");
    if (path.startsWith("/") || path.includes("..") || /^[a-zA-Z]:/.test(path)) fail("path_escapes_root", "Il percorso deve restare dentro la cartella");
    const prev = action.preview?.type === "file" ? action.preview : null;
    const folderId = prev?.folder_id ?? action.resource_id ?? "";
    const old = OLD_FILES[`${folderId}:${path}`] ?? null;
    const content = str(a.content);
    return {
      summary: `${old === null ? "Crea" : "Sovrascrivi"} ${path} in ${prev?.folder_label ?? action.resource_label ?? ""}`,
      preview: {
        type: "file",
        folder_id: folderId,
        folder_label: prev?.folder_label ?? action.resource_label ?? "",
        path,
        operation: old === null ? "create" : "overwrite",
        old_size: old?.length ?? null,
        new_size: new TextEncoder().encode(content).length,
        is_binary: false,
        diff: unifiedDiff(path, old ?? "", content),
        truncated: false,
      },
    };
  }
  if (tool === "telegram_send_message") {
    const text = str(a.text);
    if (!text.trim()) fail("invalid_input", "Il testo del messaggio non può essere vuoto");
    // Like Telegram: UTF-16 code units (an emoji counts two), which is what `length` counts.
    if (text.length > 4096) fail("invalid_input", "Il testo supera i 4096 caratteri ammessi da Telegram (le emoji contano doppio)");
    const prev = action.preview?.type === "telegram" ? action.preview : null;
    const wanted = str(a.chat).trim().toLowerCase();
    const chat = tg.chats.find((c) => c.access === "allowed" && (c.id === wanted || c.title.toLowerCase() === wanted));
    if (!chat) fail("not_found", `Nessuna chat autorizzata corrisponde a «${str(a.chat)}»`);
    return {
      summary: telegramSummary(chat.title, text),
      preview: { type: "telegram", chat_id: chat.id, chat_title: chat.title, chat_kind: chat.kind, chat_username: chat.username, chat_tg_id: chat.tg_chat_id, text, reply_to: prev?.chat_id === chat.id ? prev.reply_to : null, silent: a.silent === true },
    };
  }
  // Operations: keep the previous preview, refresh the visible fields from the args.
  const prev = action.preview?.type === "operation" ? clone(action.preview) : null;
  if (prev) {
    for (const f of prev.fields) {
      if (f.label === "Percorso" && typeof a.path === "string") f.value = a.path;
      if (f.label === "A" && typeof a.destination === "string") f.value = a.destination;
      if (f.label === "A" && typeof a.to === "string") f.value = a.to;
      if (f.label === "Da" && typeof a.from === "string") f.value = a.from;
    }
  }
  return { summary: action.summary, preview: prev };
}

function resultFor(action: Action): { ok: true; result: JsonValue } | { ok: false; error: string } {
  const a = (typeof action.args === "object" && action.args && !Array.isArray(action.args) ? action.args : {}) as Record<string, JsonValue>;
  switch (action.tool) {
    case "mail_send":
      return { ok: true, result: { message_id: `<${Date.now()}.flusso@studiorossi.it>`, accepted: addresses(a.to).map((x) => x.email), saved_to_sent: true } };
    case "mail_reply":
      return { ok: true, result: { message_id: `<${Date.now()}.re.flusso@studiorossi.it>`, in_reply_to: a.uid ?? null, saved_to_sent: true } };
    case "mail_save_draft":
      return { ok: true, result: { saved: true, folder: "Bozze", uid: 1200 + Math.floor(Math.random() * 90) } };
    case "mail_move":
      if (str(a.destination) === "Archivio/Newsletter") {
        return { ok: false, error: "La cartella «Archivio/Newsletter» non esiste nell'account Personale. Cartelle simili: «Archivio», «Newsletter»." };
      }
      return { ok: true, result: { moved: Array.isArray(a.uids) ? a.uids.length : 0, destination: a.destination ?? null } };
    case "mail_set_flags":
      return { ok: true, result: { updated: Array.isArray(a.uids) ? a.uids.length : 0 } };
    case "mail_delete": {
      const n = Array.isArray(a.uids) ? a.uids.length : 0;
      const permanent = action.preview?.type === "operation" && action.preview.destructive_permanent;
      return { ok: true, result: permanent ? { deleted: n, permanent: true } : { moved_to_trash: n } };
    }
    case "files_write":
      return { ok: true, result: { path: a.path ?? null, size: new TextEncoder().encode(str(a.content)).length, created: action.preview?.type === "file" && action.preview.operation === "create" } };
    case "files_mkdir":
      return { ok: true, result: { path: a.path ?? null, kind: "dir" } };
    case "files_move":
      return { ok: true, result: { from: a.from ?? null, to: a.to ?? null } };
    case "files_delete":
      return { ok: true, result: { deleted: a.path ?? null, recursive: a.recursive ?? false } };
    case "telegram_send_message":
      return sendTelegramMessage(action);
    default:
      return { ok: true, result: { ok: true } };
  }
}

/** pending -> approved -> executing -> done/failed, with events along the way. */
async function decideAndExecute(action: Action, decidedBy: Action["decided_by"], note: string | null, approverName: string | null = null): Promise<Action> {
  // Like the engine's approval hold: nothing starts executing while an update installs.
  if (isUpdateBusy()) fail("conflict", "È in corso l'installazione di un aggiornamento: le approvazioni sono sospese fino al riavvio dell'app.");
  if (action.status !== "pending") fail("conflict", "L'azione non è più in attesa");
  if (action.expires_at && Date.parse(action.expires_at) < Date.now()) fail("conflict", "L'azione è scaduta");
  action.status = "approved";
  action.decided_at = nowIso();
  action.decided_by = decidedBy;
  action.decided_by_name = approverName;
  action.decision_note = note;
  emitQueue();
  await sleep(150);
  action.status = "executing";
  emitQueue();
  const started = Date.now();
  await sleep(700 + Math.random() * 900);
  const outcome = resultFor(action);
  action.executed_at = nowIso();
  if (outcome.ok) {
    action.status = "done";
    action.result = outcome.result;
  } else {
    action.status = "failed";
    action.error = outcome.error;
  }
  emitQueue();
  logActivity({
    api_key_id: action.api_key_id,
    api_key_name: action.api_key_name,
    kind: "execute",
    tool: action.tool,
    // Like the engine: a decision taken from Telegram says who took it.
    summary: approverName ? `${outcome.ok ? "Eseguita" : "Fallita"}: ${action.summary} (approvata da ${approverName} via Telegram)` : action.summary,
    ok: outcome.ok,
    error: outcome.ok ? null : outcome.error,
    duration_ms: Date.now() - started,
    action_id: action.id,
    origin: approverName ? "telegram" : null,
    actor: approverName,
  });
  return clone(action);
}

function getAction(id: string): Action {
  return findOr404(state.actions, id, "Azione");
}

// ---------------------------------------------------------------------------------------------
// Tags usage
// ---------------------------------------------------------------------------------------------

function tagUsage(tag: Tag): TagWithUsage {
  const tools = state.tools.filter((t) => t.tag_ids.includes(tag.id)).length;
  const mail = state.mailAccounts.filter((t) => t.tag_ids.includes(tag.id)).length;
  const folders = state.folders.filter((t) => t.tag_ids.includes(tag.id)).length;
  const guidelines = state.guidelines.filter((t) => t.tag_ids.includes(tag.id)).length;
  const chats = tg.chats.filter((t) => t.tag_ids.includes(tag.id)).length;
  return { ...tag, usage: { tools, mail_accounts: mail, folders, guidelines, telegram_chats: chats, total: tools + mail + folders + guidelines + chats } };
}

function validateTagName(name: string, exceptId?: string): string {
  const n = name.trim();
  if (!n) fail("invalid_input", "Il nome del tag non può essere vuoto");
  if (/[\s,]/.test(n)) fail("invalid_input", "Il nome del tag non può contenere spazi o virgole");
  if (n.length > 40) fail("invalid_input", "Il nome del tag è troppo lungo (max 40)");
  if (state.tags.some((t) => t.id !== exceptId && t.name.toLowerCase() === n.toLowerCase())) fail("conflict", `Esiste già un tag «${n}»`);
  return n;
}

// ---------------------------------------------------------------------------------------------
// Guidelines preview
// ---------------------------------------------------------------------------------------------

function applicableGuidelines(tagIds: string[] | null): Guideline[] {
  return state.guidelines
    .filter((g) => g.enabled && (g.scope === "global" || tagIds === null || g.tag_ids.some((t) => tagIds.includes(t))))
    .sort((a, b) => a.sort - b.sort);
}

function visibleTagsForKey(keyId: string | null | undefined): string[] | null {
  if (!keyId) return null;
  const key = state.apiKeys.find((k) => k.id === keyId);
  if (!key) return null;
  const sel = key.scopes.tools;
  if (sel.mode === "all") return null;
  if (sel.mode === "tags") return [...sel.ids, "00000000-0000-7000-8000-000000000003"];
  if (sel.mode === "only") return Array.from(new Set(state.tools.filter((t) => sel.ids.includes(t.name)).flatMap((t) => t.tag_ids)));
  return [];
}

// ---------------------------------------------------------------------------------------------
// Connection test
// ---------------------------------------------------------------------------------------------

async function fakeTest(ok: boolean, okMessage: string, failMessage: string, details: string[], errorCode = "auth_failed"): Promise<ConnectionTestResult> {
  await sleep(900 + Math.random() * 700);
  return ok
    ? { ok: true, message: okMessage, latency_ms: 120 + Math.round(Math.random() * 180), details, error_code: null }
    : { ok: false, message: failMessage, latency_ms: 300 + Math.round(Math.random() * 400), details: [], error_code: errorCode };
}

/** Same wording as flusso-mail's `test_connection` (conn::security_label and lib.rs). */
const securityLabel = (s: MailSecurity) => (s === "tls" ? "TLS" : s === "starttls" ? "STARTTLS" : "senza cifratura");

function mailTestDetails(a: Pick<MailAccountInput, "imap_security" | "smtp_security" | "can_send">, inbox: number): string[] {
  return [
    `IMAP ok (${securityLabel(a.imap_security)}): ${inbox} messaggi in INBOX; estensioni: MOVE, UIDPLUS, SPECIAL-USE`,
    a.can_send ? `SMTP ok (${securityLabel(a.smtp_security)})` : "SMTP non provato: l'invio è disattivato per questo account",
  ];
}

// Backend errors read "<kind>: <protocol>: <server text>" (BackendError Display + with_context).
const MAIL_AUTH_FAILED = "authentication failed: IMAP: [AUTHENTICATIONFAILED] Invalid credentials (Failure); SMTP: 535 5.7.8 Username and Password not accepted";

/** Like the store: revoking or deleting a key cancels what it still has in the queue. */
function cancelPendingOfKey(keyId: string): void {
  let changed = false;
  for (const a of state.actions) {
    if (a.api_key_id !== keyId || a.status !== "pending") continue;
    a.status = "cancelled";
    a.decided_at = nowIso();
    a.decided_by = "system";
    a.decision_note = "Annullata: la chiave API che l'ha chiesta è stata revocata o eliminata";
    changed = true;
  }
  if (changed) emitQueue();
}

const IMPORT_SECURITY_WARNINGS = [
  "ATTENZIONE: la chiave API «Claude Desktop» può chiedere azioni esecutive (invio email, scrittura e cancellazione di file). Chi conosce questa chiave può usarla: importala solo se l'hai creata tu",
  "ATTENZIONE: la chiave API «Claude Desktop» ha permessi Telegram (lettura e invio) sulle chat che autorizzi",
  "ATTENZIONE: regola automatica: «mail_save_draft» richiesto da qualunque chiave su qualunque risorsa verrà approvato ed eseguito senza chiedere",
];

const emptyCounts = (): ImportCounts => ({
  tags: 0,
  taggings: 0,
  mail_accounts: 0,
  categories: 0,
  folders: 0,
  api_keys: 0,
  tool_settings: 0,
  auto_rules: 0,
  guidelines: 0,
  secrets: 0,
  telegram_chats: 0,
});

function currentCounts(): ImportCounts {
  return {
    ...emptyCounts(),
    tags: state.tags.length,
    taggings: state.tools.reduce((n, t) => n + t.tag_ids.length, 0),
    mail_accounts: state.mailAccounts.length,
    categories: state.categories.length,
    folders: state.folders.length,
    api_keys: state.apiKeys.length,
    tool_settings: state.tools.length,
    auto_rules: state.rules.length,
    guidelines: state.guidelines.length,
    telegram_chats: tg.chats.filter((c) => c.access !== "pending").length,
  };
}

const gdriveFlows = new Map<string, { cancelled: boolean }>();

function randomKey(): string {
  const alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
  const bytes = crypto.getRandomValues(new Uint8Array(40));
  return `flusso_${Array.from(bytes, (b) => alphabet[b % alphabet.length]).join("")}`;
}

function setAutoAll(value: Settings["approval"]["auto_all_until"]): void {
  state.settings.approval.auto_all_until = value;
  emit("settings-changed", state.settings);
}

// ---------------------------------------------------------------------------------------------
// Command handlers
// ---------------------------------------------------------------------------------------------

type Handlers = { [K in CommandName]: (args: CommandArgs<K>) => CommandResult<K> | Promise<CommandResult<K>> };

const handlers = {
  // ------------------------------------------------------------------ Queue
  actions_list: ({ filter }) => {
    const search = filter.search?.trim().toLowerCase();
    const tagTools = filter.tag_id ? new Set(state.tools.filter((t) => t.tag_ids.includes(filter.tag_id as string)).map((t) => t.name)) : null;
    const items = state.actions
      .filter((a) => !filter.statuses?.length || filter.statuses.includes(a.status))
      .filter((a) => !filter.tool || a.tool === filter.tool)
      .filter((a) => !filter.api_key_id || a.api_key_id === filter.api_key_id)
      .filter((a) => !tagTools || tagTools.has(a.tool))
      .filter(
        (a) =>
          !search ||
          [a.summary, a.tool, a.api_key_name ?? "", a.resource_label ?? "", a.decision_note ?? ""].some((s) => s.toLowerCase().includes(search)),
      )
      .sort((x, y) => (filter.oldest_first ? x.created_at.localeCompare(y.created_at) : y.created_at.localeCompare(x.created_at)));
    return paginate(items, filter.limit, filter.offset);
  },
  action_get: ({ id }) => clone(getAction(id)),
  action_counts: () => counts(),
  action_approve: ({ id, note }) => decideAndExecute(getAction(id), "user", note ?? null),
  action_reject: ({ id, note }) => {
    const a = getAction(id);
    if (a.status !== "pending") fail("conflict", "L'azione non è più in attesa");
    a.status = "rejected";
    a.decided_at = nowIso();
    a.decided_by = "user";
    a.decision_note = note?.trim() || null;
    emitQueue();
    return clone(a);
  },
  action_preview_args: ({ id, args }) => {
    const a = getAction(id);
    return clone(buildPreview(a, args));
  },
  action_edit_approve: ({ id, args, note }) => {
    const a = getAction(id);
    if (a.status !== "pending") fail("conflict", "L'azione non è più in attesa");
    const built = buildPreview(a, args);
    a.original_args ??= a.args;
    a.args = args;
    a.summary = built.summary;
    a.preview = built.preview;
    return decideAndExecute(a, "user", note ?? null);
  },
  actions_approve_bulk: async ({ ids }) => {
    const results = await Promise.allSettled(ids.map((id) => decideAndExecute(getAction(id), "user", null)));
    return {
      succeeded: ids.filter((_, i) => results[i].status === "fulfilled"),
      failed: results.flatMap((r, i) => (r.status === "rejected" ? [{ id: ids[i], error: String((r.reason as { message?: string }).message ?? r.reason) }] : [])),
    };
  },
  actions_reject_bulk: ({ ids, note }) => {
    const succeeded: string[] = [];
    const failed: { id: string; error: string }[] = [];
    for (const id of ids) {
      const a = state.actions.find((x) => x.id === id);
      if (!a || a.status !== "pending") {
        failed.push({ id, error: "L'azione non è più in attesa" });
        continue;
      }
      a.status = "rejected";
      a.decided_at = nowIso();
      a.decided_by = "user";
      a.decision_note = note?.trim() || null;
      succeeded.push(id);
    }
    emitQueue();
    return { succeeded, failed };
  },
  action_create_rule: async ({ id, how }) => {
    const a = getAction(id);
    if (a.status !== "pending") fail("conflict", "L'azione non è più in attesa");
    const rule: AutoRule = {
      id: mockId(),
      tool: a.tool,
      api_key_id: how.same_key ? a.api_key_id : null,
      resource_kind: how.same_resource ? a.resource_kind : null,
      resource_id: how.same_resource ? a.resource_id : null,
      note: how.note?.trim() || null,
      enabled: true,
      created_at: nowIso(),
      hits: 1,
    };
    state.rules.push(rule);
    // Like the engine: approve and run now. A failed run keeps the rule (the action was
    // approved) and is reported through the returned action.
    await decideAndExecute(a, `rule:${rule.id}`, null).catch(() => undefined);
    return { rule: clone(rule), action: clone(a) };
  },
  auto_approve_set: ({ duration }) => {
    const value =
      duration === "off" ? null : duration === "forever" ? "forever" : new Date(Date.now() + (duration === "15m" ? 15 : 60) * 60_000).toISOString();
    setAutoAll(value);
    return clone(state.settings);
  },
  server_set_paused: ({ paused }) => {
    state.settings.server.paused = paused;
    const status = serverStatus();
    emit("server-status", status);
    emit("settings-changed", state.settings);
    logActivity({ api_key_id: null, api_key_name: null, kind: "system", tool: null, summary: paused ? "Server MCP in pausa" : "Server MCP ripreso", ok: true, error: null, duration_ms: null, action_id: null });
    return status;
  },

  // ------------------------------------------------------------------ Activity
  activity_list: ({ filter }) => paginate(filterActivity(filter), filter.limit, filter.offset),
  activity_export_csv: async ({ filter }) => {
    await sleep(300);
    return { path: "C:\\Users\\mario\\Downloads\\flusso-attivita.csv", count: filterActivity(filter).length };
  },

  // ------------------------------------------------------------------ Mail
  mail_accounts_list: () => clone(state.mailAccounts),
  mail_account_get: ({ id }) => clone(findOr404(state.mailAccounts, id, "Account")),
  mail_account_create: ({ input, password }) => {
    if (!input.name.trim()) fail("invalid_input", "Il nome non può essere vuoto");
    if (!EMAIL_RE.test(input.email)) fail("invalid_input", "Indirizzo email non valido");
    if (state.mailAccounts.some((m) => m.name.toLowerCase() === input.name.trim().toLowerCase())) fail("conflict", `Esiste già un account «${input.name}»`);
    const id = mockId();
    const acc: MailAccount = {
      id,
      ...input,
      name: input.name.trim(),
      display_name: input.display_name ?? null,
      signature: input.signature ?? null,
      secret_ref: password ? `mail:${id}` : null,
      last_check_at: null,
      last_check_ok: null,
      last_check_error: null,
      created_at: nowIso(),
      updated_at: nowIso(),
      tag_ids: input.tag_ids ?? ["00000000-0000-7000-8000-000000000001"],
    };
    state.mailAccounts.push(acc);
    return clone(acc);
  },
  mail_account_update: ({ id, input, password }) => {
    const acc = findOr404(state.mailAccounts, id, "Account");
    if (state.mailAccounts.some((m) => m.id !== id && m.name.toLowerCase() === input.name.trim().toLowerCase())) fail("conflict", `Esiste già un account «${input.name}»`);
    Object.assign(acc, {
      ...input,
      display_name: input.display_name ?? null,
      signature: input.signature ?? null,
      tag_ids: input.tag_ids ?? acc.tag_ids,
      secret_ref: password ? `mail:${id}` : acc.secret_ref,
      updated_at: nowIso(),
    });
    return clone(acc);
  },
  mail_account_set_enabled: ({ id, enabled }) => {
    const acc = findOr404(state.mailAccounts, id, "Account");
    acc.enabled = enabled;
    acc.updated_at = nowIso();
    return clone(acc);
  },
  mail_account_delete: ({ id }) => {
    findOr404(state.mailAccounts, id, "Account");
    state.mailAccounts = state.mailAccounts.filter((m) => m.id !== id);
    state.rules = state.rules.filter((r) => r.resource_id !== id);
    return null;
  },
  mail_account_test: async ({ id }) => {
    const acc = findOr404(state.mailAccounts, id, "Account");
    const res = await fakeTest(!!acc.secret_ref, "Connessione riuscita (IMAP e SMTP)", MAIL_AUTH_FAILED, mailTestDetails(acc, 1287));
    acc.last_check_at = nowIso();
    acc.last_check_ok = res.ok;
    acc.last_check_error = res.ok ? null : res.message;
    return res;
  },
  mail_account_test_settings: ({ input, password, account_id }) => {
    const stored = account_id ? state.mailAccounts.find((m) => m.id === account_id)?.secret_ref : null;
    if (input.imap_host.includes("errato")) {
      return fakeTest(false, "", `network error: IMAP: cannot connect to ${input.imap_host}:${input.imap_port}: host not found`, [], "network");
    }
    return fakeTest(!!(password || stored), "Connessione riuscita (IMAP e SMTP)", MAIL_AUTH_FAILED, mailTestDetails(input, 1287));
  },

  // ------------------------------------------------------------------ Categories and folders
  categories_list: () => clone([...state.categories].sort((a, b) => a.sort - b.sort)),
  category_create: ({ input }) => {
    if (!input.name.trim()) fail("invalid_input", "Il nome non può essere vuoto");
    if (state.categories.some((c) => c.name.toLowerCase() === input.name.trim().toLowerCase())) fail("conflict", `Esiste già una categoria «${input.name}»`);
    const cat: Category = { id: mockId(), ...input, name: input.name.trim(), sort: state.categories.length };
    state.categories.push(cat);
    return clone(cat);
  },
  category_update: ({ id, input }) => {
    const cat = findOr404(state.categories, id, "Categoria");
    Object.assign(cat, input);
    return clone(cat);
  },
  category_delete: ({ id }) => {
    findOr404(state.categories, id, "Categoria");
    if (state.folders.some((f) => f.category_id === id)) fail("conflict", "La categoria contiene ancora delle cartelle");
    state.categories = state.categories.filter((c) => c.id !== id);
    return null;
  },
  categories_reorder: ({ ids }) => {
    ids.forEach((id, i) => {
      const c = state.categories.find((x) => x.id === id);
      if (c) c.sort = i;
    });
    return clone([...state.categories].sort((a, b) => a.sort - b.sort));
  },
  folders_list: () => clone(state.folders),
  folder_get: ({ id }) => clone(findOr404(state.folders, id, "Cartella")),
  folder_create: ({ input, credential }) => {
    if (!input.name.trim()) fail("invalid_input", "Il nome non può essere vuoto");
    if (input.provider === "local" && !/^([a-zA-Z]:\\|\/)/.test(input.config.path)) fail("invalid_input", "Il percorso locale deve essere assoluto");
    const id = mockId();
    const folder = {
      ...input,
      id,
      name: input.name.trim(),
      secret_ref: credential ? `folder:${id}` : null,
      created_at: nowIso(),
      updated_at: nowIso(),
      tag_ids: input.tag_ids ?? ["00000000-0000-7000-8000-000000000002"],
    } as Folder;
    state.folders.push(folder);
    return clone(folder);
  },
  folder_update: ({ id, input, credential }) => {
    const folder = findOr404(state.folders, id, "Cartella");
    const updated = {
      ...folder,
      ...input,
      tag_ids: input.tag_ids ?? folder.tag_ids,
      secret_ref: credential ? `folder:${id}` : folder.secret_ref,
      updated_at: nowIso(),
    } as Folder;
    state.folders = state.folders.map((f) => (f.id === id ? updated : f));
    return clone(updated);
  },
  folder_set_enabled: ({ id, enabled }) => {
    const folder = findOr404(state.folders, id, "Cartella");
    folder.enabled = enabled;
    return clone(folder);
  },
  folder_delete: ({ id }) => {
    findOr404(state.folders, id, "Cartella");
    state.folders = state.folders.filter((f) => f.id !== id);
    state.rules = state.rules.filter((r) => r.resource_id !== id);
    return null;
  },
  folder_test: ({ id }) => {
    const f = findOr404(state.folders, id, "Cartella");
    return fakeTest(f.provider === "local" || !!f.secret_ref, "Cartella raggiungibile", "Credenziali mancanti o non valide", [
      f.provider === "local" ? `Percorso ${f.config.path} — lettura ok` : "Autenticazione ok",
      f.access === "read_write" ? "Scrittura consentita" : "Sola lettura",
    ]);
  },
  folder_test_settings: ({ input, credential, folder_id }) => {
    const stored = folder_id ? state.folders.find((f) => f.id === folder_id)?.secret_ref : null;
    return fakeTest(input.provider === "local" || !!credential || !!stored, "Cartella raggiungibile", "Credenziali mancanti o non valide", ["Elenco della radice ok"]);
  },
  pick_directory: async () => {
    await sleep(400);
    return "C:\\Users\\mario\\Documenti\\Preventivi";
  },
  gdrive_oauth_start: async () => {
    await sleep(500);
    const flow_id = mockId();
    gdriveFlows.set(flow_id, { cancelled: false });
    return { flow_id, auth_url: `https://accounts.google.com/o/oauth2/v2/auth?client_id=mock&state=${flow_id}` };
  },
  gdrive_oauth_complete: async ({ flow_id }) => {
    const flow = gdriveFlows.get(flow_id);
    if (!flow) fail("not_found", "Flusso di autorizzazione non trovato");
    await sleep(2500);
    if (flow.cancelled) fail("cancelled", "Autorizzazione annullata");
    return { flow_id, account_email: "mario.rossi82@gmail.com" };
  },
  gdrive_oauth_cancel: ({ flow_id }) => {
    const flow = gdriveFlows.get(flow_id);
    if (flow) flow.cancelled = true;
    return null;
  },

  // ------------------------------------------------------------------ Tools
  tools_list: () => clone(state.tools),
  tool_update: ({ name, patch }) => {
    const tool = state.tools.find((t) => t.name === name);
    if (!tool) fail("not_found", "Strumento non trovato");
    if (tool.system && patch.enabled === false) fail("conflict", "Gli strumenti di sistema non si possono disattivare");
    if (patch.enabled !== null && patch.enabled !== undefined) tool.enabled = patch.enabled;
    if (patch.approval) tool.approval = patch.approval;
    return clone(tool);
  },
  auto_rules_list: () => clone(state.rules),
  auto_rule_update: ({ id, input }) => {
    const rule = findOr404(state.rules, id, "Regola");
    Object.assign(rule, { ...input, api_key_id: input.api_key_id ?? null, resource_kind: input.resource_kind ?? null, resource_id: input.resource_id ?? null, note: input.note ?? null });
    return clone(rule);
  },
  auto_rule_set_enabled: ({ id, enabled }) => {
    const rule = findOr404(state.rules, id, "Regola");
    rule.enabled = enabled;
    return clone(rule);
  },
  auto_rule_delete: ({ id }) => {
    findOr404(state.rules, id, "Regola");
    state.rules = state.rules.filter((r) => r.id !== id);
    return null;
  },

  // ------------------------------------------------------------------ Guidelines
  guidelines_list: () => clone([...state.guidelines].sort((a, b) => a.sort - b.sort)),
  guideline_create: ({ input }) => {
    if (!input.title.trim()) fail("invalid_input", "Il titolo non può essere vuoto");
    if (input.scope === "tags" && !input.tag_ids?.length) fail("invalid_input", "Scegli almeno un tag");
    const g: Guideline = {
      id: mockId(),
      ...input,
      tag_ids: input.scope === "tags" ? (input.tag_ids ?? []) : [],
      sort: state.guidelines.length,
      created_at: nowIso(),
      updated_at: nowIso(),
    };
    state.guidelines.push(g);
    return clone(g);
  },
  guideline_update: ({ id, input }) => {
    const g = findOr404(state.guidelines, id, "Linea guida");
    if (input.scope === "tags" && !input.tag_ids?.length) fail("invalid_input", "Scegli almeno un tag");
    Object.assign(g, { ...input, tag_ids: input.scope === "tags" ? (input.tag_ids ?? []) : [], updated_at: nowIso() });
    return clone(g);
  },
  guideline_set_enabled: ({ id, enabled }) => {
    const g = findOr404(state.guidelines, id, "Linea guida");
    g.enabled = enabled;
    return clone(g);
  },
  guideline_delete: ({ id }) => {
    findOr404(state.guidelines, id, "Linea guida");
    state.guidelines = state.guidelines.filter((g) => g.id !== id);
    return null;
  },
  guidelines_reorder: ({ ids }) => {
    ids.forEach((id, i) => {
      const g = state.guidelines.find((x) => x.id === id);
      if (g) g.sort = i;
    });
    return clone([...state.guidelines].sort((a, b) => a.sort - b.sort));
  },
  guidelines_preview: ({ api_key_id, tag_ids }) => {
    const visible = tag_ids ?? visibleTagsForKey(api_key_id);
    const list = applicableGuidelines(visible);
    const instructions = list.length
      ? `The user has set these guidelines. Follow them:\n\n${list.map((g) => `## ${g.title}\n${g.body}`).join("\n\n")}`
      : "";
    const tools = state.tools
      .filter((t) => visible === null || t.system || t.tag_ids.some((x) => visible.includes(x)))
      .map((t) => {
        const own = list.filter((g) => g.scope === "tags" && g.tag_ids.some((x) => t.tag_ids.includes(x)));
        return { tool: t.name, text: own.length ? `Guidelines:\n${own.map((g) => `- ${g.title}: ${g.body}`).join("\n")}` : "" };
      })
      .filter((t) => t.text);
    return { instructions, guidelines: clone(list), tools };
  },

  // ------------------------------------------------------------------ Tags
  tags_list: () => state.tags.map(tagUsage),
  tag_create: ({ input }) => {
    const tag: Tag = { id: mockId(), name: validateTagName(input.name), color: input.color, description: input.description ?? null, builtin: false };
    state.tags.push(tag);
    return clone(tag);
  },
  tag_update: ({ id, input }) => {
    const tag = findOr404(state.tags, id, "Tag");
    tag.name = validateTagName(input.name, id);
    tag.color = input.color;
    tag.description = input.description ?? null;
    return clone(tag);
  },
  tag_delete: ({ id }) => {
    const tag = findOr404(state.tags, id, "Tag");
    if (tag.builtin) fail("conflict", "I tag predefiniti non si possono eliminare");
    state.tags = state.tags.filter((t) => t.id !== id);
    const strip = <T extends { tag_ids: string[] }>(x: T) => {
      x.tag_ids = x.tag_ids.filter((t) => t !== id);
    };
    state.tools.forEach(strip);
    state.mailAccounts.forEach(strip);
    state.folders.forEach(strip);
    state.guidelines.forEach(strip);
    tg.chats.forEach(strip);
    return null;
  },
  tags_set_for_target: ({ target_kind, target_id, tag_ids }) => {
    const valid = tag_ids.filter((id) => state.tags.some((t) => t.id === id));
    const targets: Record<TagTargetKind, { tag_ids: string[]; id?: string; name?: string }[]> = {
      tool: state.tools,
      mail_account: state.mailAccounts,
      folder: state.folders,
      guideline: state.guidelines,
      telegram_chat: tg.chats,
    };
    const target = targets[target_kind].find((x) => (target_kind === "tool" ? x.name === target_id : x.id === target_id));
    if (!target) fail("not_found", "Elemento non trovato");
    target.tag_ids = valid;
    return [...valid];
  },

  // ------------------------------------------------------------------ Keys and connection
  api_keys_list: () => clone(state.apiKeys),
  api_key_create: ({ input }) => {
    if (!input.name.trim()) fail("invalid_input", "Il nome non può essere vuoto");
    const plaintext = randomKey();
    const key: ApiKey = {
      id: mockId(),
      name: input.name.trim(),
      prefix: plaintext.slice(0, 12),
      scopes: clone(input.scopes),
      note: input.note ?? null,
      expires_at: input.expires_at ?? null,
      last_used_at: null,
      revoked_at: null,
      created_at: nowIso(),
    };
    state.apiKeys.push(key);
    return { key: clone(key), plaintext };
  },
  api_key_update: ({ id, input }) => {
    const key = findOr404(state.apiKeys, id, "Chiave");
    Object.assign(key, { name: input.name.trim(), scopes: clone(input.scopes), note: input.note ?? null, expires_at: input.expires_at ?? null });
    return clone(key);
  },
  api_key_revoke: ({ id }) => {
    const key = findOr404(state.apiKeys, id, "Chiave");
    key.revoked_at ??= nowIso();
    cancelPendingOfKey(id);
    return clone(key);
  },
  api_key_delete: ({ id }) => {
    findOr404(state.apiKeys, id, "Chiave");
    state.apiKeys = state.apiKeys.filter((k) => k.id !== id);
    state.rules = state.rules.filter((r) => r.api_key_id !== id);
    cancelPendingOfKey(id);
    return null;
  },
  server_info: () => {
    const status = serverStatus();
    return {
      status,
      mcp_url: status.url,
      health_url: `http://127.0.0.1:${status.port}/health`,
      lan_urls: state.settings.server.bind_lan ? [`http://192.168.1.24:${status.port}/mcp`] : [],
      bridge_path: "C:\\Program Files\\FlussoMCP\\flusso-bridge.exe",
    };
  },
  server_restart: async () => {
    emit("server-status", { ...serverStatus(), state: "starting", started_at: null });
    await sleep(800);
    state.serverStartedAt = nowIso();
    const status = serverStatus();
    emit("server-status", status);
    return status;
  },

  // ------------------------------------------------------------------ Settings
  settings_get: () => clone(state.settings),
  settings_update: ({ patch }) => {
    const s = state.settings;
    const range = (v: number, min: number, max: number, label: string) => {
      if (!Number.isInteger(v) || v < min || v > max) fail("invalid_input", `${label}: valore fuori intervallo (${min}–${max})`);
      return v;
    };
    if (patch.server_port != null) s.server.port = range(patch.server_port, 1024, 65535, "Porta");
    if (patch.server_bind_lan != null) s.server.bind_lan = patch.server_bind_lan;
    if (patch.approval_wait_seconds != null) s.approval.wait_seconds = range(patch.approval_wait_seconds, 0, 45, "Attesa");
    if (patch.approval_expire_hours != null) s.approval.expire_hours = range(patch.approval_expire_hours, 1, 720, "Scadenza");
    if (patch.ui_theme != null) s.ui.theme = patch.ui_theme;
    if (patch.ui_language != null) s.ui.language = patch.ui_language;
    if (patch.backup_auto != null) s.backup.auto = patch.backup_auto;
    if (patch.backup_keep != null) s.backup.keep = range(patch.backup_keep, 1, 365, "Backup da conservare");
    if (patch.app_close_to_tray != null) s.app.close_to_tray = patch.app_close_to_tray;
    if (patch.notifications_enabled != null) s.notifications.enabled = patch.notifications_enabled;
    if (patch.updates_auto_check != null) {
      // Turning the automatic check on runs one soon, like the app.
      if (patch.updates_auto_check && !s.updates.auto_check) window.setTimeout(() => void runUpdateCheck("auto"), 2_000);
      s.updates.auto_check = patch.updates_auto_check;
    }
    if (patch.telegram_detail != null) s.telegram.detail = patch.telegram_detail;
    if (patch.telegram_notify_updates != null) s.telegram.notify_updates = patch.telegram_notify_updates;
    if (patch.telegram_retention_days != null) s.telegram.retention_days = range(patch.telegram_retention_days, 1, 365, "Giorni di conservazione");
    if (patch.telegram_enabled != null && patch.telegram_enabled !== s.telegram.enabled) {
      s.telegram.enabled = patch.telegram_enabled;
      refreshTelegram();
    }
    emit("settings-changed", s);
    return clone(s);
  },
  config_export: async ({ passphrase }) => {
    if (passphrase && passphrase.length < 8) fail("invalid_input", "La passphrase deve avere almeno 8 caratteri");
    await sleep(passphrase ? 1200 : 400);
    return { path: "C:\\Users\\mario\\Documenti\\configurazione.flusso.json", count: null };
  },
  config_import_pick: async () => {
    await sleep(400);
    return {
      path: "C:\\Users\\mario\\Downloads\\studio.flusso.json",
      preview: {
        format_version: 1,
        app_version: "0.1.0",
        exported_at: iso(3 * 86_400_000),
        counts: { ...currentCounts(), secrets: 4 },
        conflicts: [
          { kind: "mail_account", id: ACC_WORK, name: "Studio", resolution: "update_existing" },
          { kind: "tag", id: "x", name: "clienti", resolution: "merge_by_name" },
        ],
        has_secrets: true,
        // Same wording as flusso-core (config.rs): security warnings start with "ATTENZIONE:".
        warnings: [
          ...IMPORT_SECURITY_WARNINGS,
          ...(tg.chats.length ? ["Le chat Telegram del file arrivano come «nuove»: l'IA non le vede finché non le autorizzi di nuovo nella pagina Telegram."] : []),
          // The file has passwords and this installation has no bot yet: one of them may be a bot token.
          ...(tg.bot
            ? []
            : [
                "ATTENZIONE: se tra le password del file c'è il token di un bot Telegram, viene importato (a bot spento). Chiunque abbia questo file e la sua passphrase può usare quel bot: leggere i messaggi che riceve e scrivere a suo nome. Se il file è passato da altre mani, rigenera il token da BotFather (/revoke) prima di riaccendere il bot.",
              ]),
        ],
      },
    };
  },
  config_import_apply: async ({ mode, passphrase }) => {
    await sleep(900);
    if (passphrase !== undefined && passphrase !== null && passphrase !== "" && passphrase !== "passphrase") fail("wrong_passphrase", "Passphrase errata: nessuna modifica applicata");
    return {
      mode,
      counts: { ...currentCounts(), secrets: passphrase ? 4 : 0 },
      warnings: [...IMPORT_SECURITY_WARNINGS, ...(passphrase ? [] : ["Password non importate: nessuna passphrase indicata"])],
    };
  },
  backup_now: async () => {
    await sleep(600);
    const at = new Date();
    const stamp = at.toISOString().replace(/[-:]/g, "").replace("T", "-").slice(0, 15);
    const info: BackupInfo = { file_name: `flusso-${stamp}.db`, size_bytes: 418_304, created_at: at.toISOString(), safety_copy: false };
    state.backups.unshift(info);
    state.backups = state.backups.slice(0, state.settings.backup.keep);
    return clone(info);
  },
  backups_list: () => clone(state.backups),
  backup_restore: ({ file_name }) => {
    if (!state.backups.some((b) => b.file_name === file_name)) fail("not_found", "Backup non trovato");
    state.pendingRestore = file_name;
    return { file_name, restart_required: true };
  },
  backup_restore_cancel: () => {
    const was = state.pendingRestore !== null;
    state.pendingRestore = null;
    return was;
  },
  app_info: () => ({
    name: "FlussoMCP",
    version: sessionStorage.getItem("flusso.mockUpdated") ?? "0.1.0",
    data_dir: "C:\\Users\\mario\\AppData\\Roaming\\FlussoMCP",
    db_path: "C:\\Users\\mario\\AppData\\Roaming\\FlussoMCP\\flusso.db",
    backups_dir: "C:\\Users\\mario\\AppData\\Roaming\\FlussoMCP\\backups",
    vault: "keychain",
    os: "windows (anteprima browser)",
    arch: "x86_64",
    pending_restore: state.pendingRestore,
  }),
  open_data_dir: () => null,
  app_restart: () => {
    window.setTimeout(() => window.location.reload(), 200);
    return null;
  },

  // ------------------------------------------------------------------ Updates
  update_status: () => clone(update.status),
  update_check: async () => {
    if (update.status.state === "checking" || isUpdateBusy()) return clone(update.status);
    return clone(await runUpdateCheck("manual"));
  },
  update_install: () => {
    const s = update.status;
    const version = s.state === "available" ? s.version : s.state === "error" && s.version ? s.version : null;
    if (s.state === "unsupported") fail("invalid_input", s.reason);
    if (isUpdateBusy()) return clone(s);
    if (!version) fail("invalid_input", "Non c'è nessun aggiornamento da installare: controlla di nuovo.");
    const c = counts();
    const running = c.executing + c.approved;
    if (running > 0) fail("conflict", running === 1 ? "Un'azione approvata è ancora in esecuzione: attendi che finisca, poi aggiorna (il riavvio la interromperebbe)." : `${running} azioni approvate sono ancora in esecuzione: attendi che finiscano, poi aggiorna (il riavvio le interromperebbe).`);
    simulateInstall(version);
    return clone(update.status);
  },
  update_skip_version: () => {
    const v = updateVersionOf(update.status);
    if (isUpdateBusy()) fail("invalid_input", "L'aggiornamento è già in corso: non si può più saltare questa versione.");
    if (!v) fail("invalid_input", "Non c'è nessun aggiornamento da saltare.");
    state.settings.updates.skipped_version = v;
    emit("settings-changed", state.settings);
    setUpdate({ state: "idle" });
    return clone(update.status);
  },
  update_dismiss: () => clone(update.status),

  // ------------------------------------------------------------------ Telegram (simulated bot: see below)
  telegram_status: () => telegramStatus(),
  telegram_connect: async ({ token }) => {
    const value = token.trim();
    if (!/^\d{5,20}:[A-Za-z0-9_-]{30,}$/.test(value)) fail("invalid_input", "Questo non sembra il token di un bot Telegram: copialo per intero da BotFather.");
    await sleep(900 + Math.random() * 500);
    const botId = value.slice(0, value.indexOf(":"));
    if (/^0+$/.test(botId)) fail("auth_failed", "Telegram non accetta questo token: copialo di nuovo per intero da BotFather.");
    if (/^1+$/.test(botId)) fail("network", "Telegram non è raggiungibile: controlla la connessione e riprova.");
    if (/^2+$/.test(botId)) fail("conflict", "Questo bot è collegato a un altro servizio (webhook). Usa un bot dedicato a FlussoMCP.");
    if (tg.bot && /^9+$/.test(botId)) fail("conflict", "Il token appartiene a un altro bot. Per cambiare bot scollega prima quello attuale.");
    const first = !tg.bot;
    tg.bot ??= clone(TG_BOT);
    // A token that Telegram accepts ends whatever was wrong with the old one.
    tg.fault = null;
    window.clearTimeout(tg.retryTimer);
    tg.connection = state.settings.telegram.enabled ? { state: "online", since: nowIso() } : { state: "disabled" };
    if (first) logActivity({ api_key_id: null, api_key_name: null, kind: "system", tool: null, summary: `Bot Telegram collegato: @${tg.bot.username}`, ok: true, error: null, duration_ms: null, action_id: null });
    emitTelegram();
    return telegramStatus();
  },
  telegram_disconnect: async () => {
    await sleep(500);
    if (tg.bot) logActivity({ api_key_id: null, api_key_name: null, kind: "system", tool: null, summary: "Bot Telegram scollegato", ok: true, error: null, duration_ms: null, action_id: null });
    const chatIds = new Set(tg.chats.map((c) => c.id));
    window.clearTimeout(tg.linkTimer);
    window.clearTimeout(tg.retryTimer);
    Object.assign(tg, { connection: { state: "not_configured" }, bot: null, fault: null, link: null, linkFailure: null, needsReview: false, approvers: [], chats: [], messages: [] });
    state.rules = state.rules.filter((r) => r.resource_kind !== "telegram_chat");
    for (const key of state.apiKeys) {
      const sel = key.scopes.telegram.chats;
      if (sel.mode === "only") sel.ids = sel.ids.filter((id) => !chatIds.has(id));
    }
    emitTelegram();
    return telegramStatus();
  },
  telegram_test: async (): Promise<ConnectionTestResult> => {
    if (!tg.bot) return { ok: false, message: "Nessun bot configurato.", latency_ms: null, details: [], error_code: "not_found" };
    const state_ = tg.connection.state;
    if (state_ === "unauthorized") return fakeTest(false, "", "Telegram non accetta il token del bot.", [], "auth_failed");
    if (state_ === "offline") return fakeTest(false, "", "Telegram non è raggiungibile.", [], "network");
    // Like the service: the bot answering is not enough, the test message must arrive.
    if (!tg.approvers.length) return fakeTest(true, `Il bot @${tg.bot.username} risponde. Nessun approvatore a cui scrivere.`, "", []);
    if (telegramScenario === "test-blocked") {
      const names = tg.approvers.map((a) => a.name).join(", ");
      return fakeTest(false, "", `Il bot @${tg.bot.username} risponde, ma il messaggio di prova non è arrivato a ${names}. Deve aprire la chat con il bot su Telegram e premere Avvia (o sbloccarlo).`, tg.approvers.map((a) => `${a.name}: messaggio di prova non consegnato`), "not_delivered");
    }
    return fakeTest(true, `Il bot @${tg.bot.username} risponde e il messaggio di prova è stato consegnato.`, "", tg.approvers.map((a) => `${a.name}: messaggio di prova inviato`));
  },
  telegram_link_start: () => {
    if (tg.connection.state !== "online" || !tg.bot) fail("conflict", "Il bot non è in linea: riprova quando è collegato a Telegram.");
    if (tg.approvers.length >= 5) fail("conflict", "Hai già il numero massimo di approvatori: rimuovine uno per collegarne un altro.");
    return startTelegramLink();
  },
  telegram_link_cancel: () => {
    window.clearTimeout(tg.linkTimer);
    tg.link = null;
    tg.linkFailure = null;
    emitTelegram();
    return null;
  },
  telegram_approvers_list: () => clone(tg.approvers),
  telegram_approver_revoke: ({ id }) => {
    const approver = tg.approvers.find((a) => a.id === id);
    if (!approver) fail("not_found", "Approvatore Telegram non trovato o già eliminato.");
    tg.approvers = tg.approvers.filter((a) => a.id !== id);
    for (const c of tg.chats) if (c.kind === "private" && c.tg_chat_id === approver.tg_user_id) c.is_approver = false;
    logActivity({ api_key_id: null, api_key_name: null, kind: "system", tool: null, summary: `Approvatore Telegram rimosso: ${approver.name}`, ok: true, error: null, duration_ms: null, action_id: null });
    emitTelegram();
    return null;
  },
  telegram_chats_list: () => telegramChats(),
  telegram_chat_set_access: ({ id, access }) => {
    const chat = tg.chats.find((c) => c.id === id);
    if (!chat) fail("not_found", "Chat Telegram non trovata o già eliminata.");
    chat.access = access;
    // Like the store: a change of access accepts the name the chat has now (allowing freezes it).
    chat.title = chat.live_title ?? chat.title;
    chat.live_title = null;
    // Blocking forgets what was stored; back to "new" keeps it.
    if (access === "blocked") tg.messages = tg.messages.filter((m) => m.chat_id !== id);
    emitTelegram();
    return telegramChats().find((c) => c.id === id) as TelegramChat;
  },
  telegram_chat_delete: ({ id }) => {
    if (!tg.chats.some((c) => c.id === id)) fail("not_found", "Chat Telegram non trovata o già eliminata.");
    tg.chats = tg.chats.filter((c) => c.id !== id);
    tg.messages = tg.messages.filter((m) => m.chat_id !== id);
    state.rules = state.rules.filter((r) => r.resource_id !== id);
    for (const key of state.apiKeys) {
      const sel = key.scopes.telegram.chats;
      if (sel.mode === "only") sel.ids = sel.ids.filter((x) => x !== id);
    }
    emitTelegram();
    return null;
  },
  telegram_messages_list: ({ chat_id, limit, before }) => {
    if (!tg.chats.some((c) => c.id === chat_id)) fail("not_found", "Chat Telegram non trovata o già eliminata.");
    const l = Math.min(Math.max(limit ?? 50, 1), 500);
    const all = tg.messages.filter((m) => m.chat_id === chat_id).sort((x, y) => x.date.localeCompare(y.date));
    const cut = before ? all.findIndex((m) => m.id === before) : -1;
    const older = cut >= 0 ? all.slice(0, cut) : all;
    return { items: clone(older.slice(-l)), total: older.length, limit: l, offset: 0 };
  },
  telegram_messages_clear: ({ chat_id }) => {
    if (!tg.chats.some((c) => c.id === chat_id)) fail("not_found", "Chat Telegram non trovata o già eliminata.");
    tg.messages = tg.messages.filter((m) => m.chat_id !== chat_id);
    emitTelegram();
    return null;
  },
} satisfies Handlers;

// Compile-time check: every command of the contract has a handler (and nothing else).
const _exhaustive: Record<CommandName, unknown> = handlers;
void _exhaustive;
type _NoExtra = Exclude<keyof typeof handlers, keyof Commands> extends never ? true : never;
const _noExtra: _NoExtra = true;
void _noExtra;

function filterActivity(filter: ActivityFilter): ActivityEntry[] {
  const search = filter.search?.trim().toLowerCase();
  return state.activity
    .filter((e) => !filter.kinds?.length || filter.kinds.includes(e.kind))
    .filter((e) => !filter.tool || e.tool === filter.tool)
    .filter((e) => !filter.api_key_id || e.api_key_id === filter.api_key_id)
    .filter((e) => filter.ok === null || filter.ok === undefined || e.ok === filter.ok)
    .filter((e) => !filter.action_id || e.action_id === filter.action_id)
    .filter((e) => !filter.origin || e.origin === filter.origin)
    .filter((e) => !filter.since || e.ts >= filter.since)
    .filter((e) => !filter.until || e.ts <= filter.until)
    .filter((e) => !search || [e.summary, e.tool ?? "", e.api_key_name ?? "", e.error ?? ""].some((s) => s.toLowerCase().includes(search)));
}

/** Simulated latency so loading states are visible but never annoying. */
function latencyFor(name: CommandName): number {
  if (name === "action_counts" || name === "settings_get") return 40;
  return 120 + Math.random() * 200;
}

export async function mockInvoke<K extends CommandName>(name: K, args: CommandArgs<K>): Promise<CommandResult<K>> {
  await sleep(latencyFor(name));
  const handler = handlers[name] as unknown as (a: CommandArgs<K>) => CommandResult<K> | Promise<CommandResult<K>>;
  return clone(await handler(args));
}

// ---------------------------------------------------------------------------------------------
// Simulated updater. Scenario from the URL, e.g. `?update=unsupported`:
//   available (default) | none (up to date) | error (install fails half way) |
//   check-error (manual checks fail) | unsupported (Linux deb install) | unknown-size
// ---------------------------------------------------------------------------------------------

const MOCK_CURRENT = "0.1.0";
const MOCK_NEXT = "0.2.0";
const MOCK_NOTES = `## Novità
- **Aggiornamenti dall'app**: FlussoMCP ti avvisa quando esce una nuova versione e si aggiorna solo se lo approvi.
- Il **Flusso** mostra quante azioni sono in attesa prima di riavviare.
- Nuova voce \`Controlla aggiornamenti\` nella palette comandi.

## Correzioni
- Il server MCP si ferma in modo pulito prima di installare.
- Testi più chiari nelle Impostazioni.`;

const updateScenario: string = (typeof window !== "undefined" && new URLSearchParams(window.location.search).get("update")) || "available";
const update: { status: UpdateStatus; failedOnce: boolean } = { status: { state: "idle" }, failedOnce: false };

function setUpdate(status: UpdateStatus): void {
  update.status = status;
  emit("update-status", status);
}

function isUpdateBusy(): boolean {
  const s = update.status.state;
  return s === "downloading" || s === "ready" || s === "installing";
}

function updateVersionOf(s: UpdateStatus): string | null {
  return "version" in s ? s.version : null;
}

async function runUpdateCheck(trigger: "auto" | "manual"): Promise<UpdateStatus> {
  const previous = update.status;
  // Like the app: the timer never hides an announced release nor interrupts an install.
  if (trigger === "auto" && !["idle", "up_to_date", "error"].includes(previous.state)) return previous;
  if (trigger === "manual") setUpdate({ state: "checking" });
  await sleep(trigger === "manual" ? 900 : 300);
  const installed = sessionStorage.getItem("flusso.mockUpdated") === MOCK_NEXT;
  if (updateScenario === "check-error") {
    if (trigger === "auto") return previous;
    setUpdate({ state: "error", message: "Impossibile contattare GitHub per gli aggiornamenti: connessione rifiutata", version: null });
    return update.status;
  }
  if (updateScenario === "none" || installed) {
    setUpdate({ state: "up_to_date", checked_at: nowIso(), current_version: installed ? MOCK_NEXT : MOCK_CURRENT });
    return update.status;
  }
  if (trigger === "auto" && state.settings.updates.skipped_version === MOCK_NEXT) {
    setUpdate(previous);
    return update.status;
  }
  const base = { version: MOCK_NEXT, current_version: MOCK_CURRENT, notes: MOCK_NOTES, pub_date: iso(2 * 86_400_000) };
  setUpdate(
    updateScenario === "unsupported"
      ? {
          state: "unsupported",
          ...base,
          reason: "FlussoMCP è installato con un pacchetto deb o rpm, che non si aggiorna da solo: scarica il nuovo pacchetto dalla pagina della release (oppure usa l'AppImage, che si aggiorna dall'app).",
          release_url: `https://github.com/inalto/FlussoMCP/releases/tag/v${MOCK_NEXT}`,
        }
      : { state: "available", ...base },
  );
  return update.status;
}

function simulateInstall(version: string): void {
  const total = updateScenario === "unknown-size" ? null : 24_318_976;
  const size = total ?? 24_318_976;
  let downloaded = 0;
  setUpdate({ state: "downloading", version, downloaded, total });
  const tick = window.setInterval(() => {
    downloaded = Math.min(size, downloaded + Math.round(size / 45 + Math.random() * (size / 60)));
    if (updateScenario === "error" && !update.failedOnce && downloaded > size * 0.55) {
      window.clearInterval(tick);
      update.failedOnce = true;
      setUpdate({ state: "error", message: "Impossibile contattare GitHub per gli aggiornamenti: connessione interrotta durante il download", version });
      return;
    }
    if (downloaded < size) {
      setUpdate({ state: "downloading", version, downloaded, total });
      return;
    }
    window.clearInterval(tick);
    setUpdate({ state: "ready", version });
    window.setTimeout(() => {
      setUpdate({ state: "installing", version });
      window.setTimeout(() => {
        // The real app relaunches on the new version; the preview reloads as "updated".
        sessionStorage.setItem("flusso.mockUpdated", version);
        window.location.reload();
      }, 2200);
    }, 900);
  }, 160);
}

// ---------------------------------------------------------------------------------------------
// Simulated Telegram bot. Scenario from the URL, e.g. `?telegram=unauthorized`:
//   ready (default: bot online, one approver, chats, messages, a message to approve) |
//   empty (no bot: the guided setup from step 1) | fresh (bot online, nobody linked yet) |
//   unauthorized | conflict | webhook | offline (retries with a live countdown) |
//   disabled | review (after an import or a restore) |
//   link-wait (the code is never used) | link-expired | link-attempts (wrong codes arrive, then
//   the code is cancelled) | link-interrupted (another program uses the bot meanwhile) |
//   test-blocked («Invia prova»: the bot answers but the message is not delivered)
// In the token field, a bot id made of one repeated digit picks an error:
//   000000:… refused, 111111:… network, 222222:… webhook, 999999:… a different bot.
// Otherwise linking succeeds after 4 s, a new chat shows up after a while, messages keep
// arriving in the allowed chats and now and then an action is approved "from Telegram".
// ---------------------------------------------------------------------------------------------

interface TelegramMock {
  connection: TelegramConnection;
  /** What stays wrong until the user fixes it (a refused token, another consumer…). */
  fault: TelegramConnection | null;
  bot: TelegramStatus["bot"];
  link: TelegramLink | null;
  linkFailure: TelegramStatus["link_failure"];
  needsReview: boolean;
  approvers: TelegramApprover[];
  chats: TelegramChat[];
  messages: TelegramMessage[];
  linkTimer: number | undefined;
  retryTimer: number | undefined;
  offlineAttempt: number;
}

function seedTelegram(): TelegramMock {
  const blank = telegramBlank || telegramScenario === "fresh";
  const fault: TelegramConnection | null =
    telegramScenario === "unauthorized"
      ? { state: "unauthorized" }
      : telegramScenario === "conflict"
        ? { state: "conflict", reason: "other_consumer" }
        : telegramScenario === "webhook"
          ? { state: "conflict", reason: "webhook" }
          : telegramScenario === "offline"
            ? { state: "offline", error: "cannot reach Telegram: connection timed out", retry_at: null }
            : null;
  const off = telegramScenario === "disabled" || telegramScenario === "review";
  return {
    connection: telegramBlank ? { state: "not_configured" } : off ? { state: "disabled" } : (fault ?? { state: "online", since: iso(2 * 3_600_000) }),
    fault,
    bot: telegramBlank ? null : clone(TG_BOT),
    link: null,
    linkFailure: null,
    needsReview: telegramScenario === "review",
    approvers: blank ? [] : seedTelegramApprovers(),
    chats: blank ? [] : seedTelegramChats(),
    messages: blank ? [] : seedTelegramMessages(),
    linkTimer: undefined,
    retryTimer: undefined,
    offlineAttempt: 0,
  };
}

const tg: TelegramMock = seedTelegram();

function telegramStatus(): TelegramStatus {
  return clone({
    connection: tg.connection,
    bot: tg.bot,
    approvers: tg.approvers.length,
    chats_allowed: tg.chats.filter((c) => c.access === "allowed").length,
    chats_pending: tg.chats.filter((c) => c.access === "pending").length,
    link: tg.link,
    link_failure: tg.linkFailure,
    needs_review: tg.needsReview,
  });
}

const emitTelegram = () => emit("telegram-status", telegramStatus());

/** Chats with the counters the store computes from the stored messages. */
function telegramChats(): TelegramChat[] {
  return clone(tg.chats).map((c) => {
    const own = tg.messages.filter((m) => m.chat_id === c.id);
    const last = own.reduce<string | null>((max, m) => (max === null || m.date > max ? m.date : max), null);
    return { ...c, message_count: own.length, last_message_at: last ?? c.last_message_at };
  });
}

/** Like `TelegramService::refresh`: follows `telegram.enabled`; switching on ends the review. */
function refreshTelegram(): void {
  if (!tg.bot) return;
  window.clearTimeout(tg.retryTimer);
  if (!state.settings.telegram.enabled) {
    window.clearTimeout(tg.linkTimer);
    tg.link = null;
    tg.connection = { state: "disabled" };
    emitTelegram();
    return;
  }
  tg.needsReview = false;
  tg.connection = { state: "connecting" };
  emitTelegram();
  tg.retryTimer = window.setTimeout(() => {
    if (tg.fault?.state === "offline") {
      tg.offlineAttempt = 0;
      retryOffline();
      return;
    }
    tg.connection = tg.fault ?? { state: "online", since: nowIso() };
    emitTelegram();
  }, 900);
}

/** Offline: a new attempt after 2, 4, 8 … 60 seconds, each one failing again. */
function retryOffline(): void {
  if (tg.fault?.state !== "offline" || !state.settings.telegram.enabled) return;
  const wait = Math.min(60, 2 ** (tg.offlineAttempt + 1));
  tg.offlineAttempt += 1;
  tg.connection = { ...tg.fault, retry_at: new Date(Date.now() + wait * 1000).toISOString() };
  emitTelegram();
  tg.retryTimer = window.setTimeout(() => {
    if (tg.fault?.state !== "offline") return;
    // The attempt itself: still offline, with no next attempt scheduled yet.
    tg.connection = { ...tg.fault, retry_at: null };
    emitTelegram();
    tg.retryTimer = window.setTimeout(retryOffline, 1200);
  }, wait * 1000);
}

const LINK_ALPHABET = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
/** Who taps Start in the simulated bot, in order. */
const LINK_PEOPLE: Pick<TelegramApprover, "tg_user_id" | "name" | "username">[] = [
  { tg_user_id: 48211907, name: "Mario Rossi", username: "mariorossi_arch" },
  { tg_user_id: 51730022, name: "Giulia Rossi", username: "giulia_r" },
  { tg_user_id: 60118834, name: "Laura Conti", username: "laura_conti" },
  { tg_user_id: 66402219, name: "Paolo Rossi", username: null },
  { tg_user_id: 70950317, name: "Segreteria Studio", username: "studiorossi_segreteria" },
];

function startTelegramLink(): TelegramLink {
  window.clearTimeout(tg.linkTimer);
  const bytes = crypto.getRandomValues(new Uint8Array(8));
  const code = Array.from(bytes, (b) => LINK_ALPHABET[b % LINK_ALPHABET.length]).join("");
  // The real code lasts 10 minutes; the "expired" scenario shortens it so the end is visible.
  const ttl = telegramScenario === "link-expired" ? 12_000 : 10 * 60_000;
  const link: TelegramLink = { code, url: `https://t.me/${tg.bot?.username ?? ""}?start=${code}`, expires_at: new Date(Date.now() + ttl).toISOString(), wrong_attempts: 0 };
  tg.link = link;
  tg.linkFailure = null;
  emitTelegram();
  const failWith = (reason: NonNullable<TelegramStatus["link_failure"]>) => () => {
    if (tg.link?.code !== code) return;
    tg.link = null;
    tg.linkFailure = reason;
    emitTelegram();
  };
  if (telegramScenario === "link-expired") tg.linkTimer = window.setTimeout(failWith("expired"), ttl);
  else if (telegramScenario === "link-attempts") {
    // Somebody types the code wrong: the page shows each attempt, then the code is cancelled.
    const wrong = (n: number) => () => {
      if (tg.link?.code !== code) return;
      if (n > 3) return failWith("too_many_attempts")();
      tg.link = { ...tg.link, wrong_attempts: n };
      emitTelegram();
      tg.linkTimer = window.setTimeout(wrong(n + 1), 2_500);
    };
    tg.linkTimer = window.setTimeout(wrong(1), 2_500);
  } else if (telegramScenario === "link-interrupted") {
    tg.linkTimer = window.setTimeout(() => {
      if (tg.link?.code !== code) return;
      tg.fault = { state: "conflict", reason: "other_consumer" };
      tg.connection = tg.fault;
      failWith("interrupted")();
    }, 5_000);
  }
  else if (telegramScenario === "link-wait") tg.linkTimer = window.setTimeout(failWith("expired"), ttl);
  else tg.linkTimer = window.setTimeout(() => tg.link?.code === code && linkTelegramApprover(), 4_000);
  return clone(link);
}

function linkTelegramApprover(): void {
  const person = LINK_PEOPLE.find((p) => !tg.approvers.some((a) => a.tg_user_id === p.tg_user_id)) ?? LINK_PEOPLE[0];
  const approver: TelegramApprover = { id: mockId(), ...person, linked_at: nowIso(), last_seen_at: nowIso() };
  tg.approvers.push(approver);
  // The private chat of an approver is a known chat too: hidden from the AI until allowed.
  const own = tg.chats.find((c) => c.tg_chat_id === person.tg_user_id);
  if (own) own.is_approver = true;
  else tg.chats.push({ id: mockId(), tg_chat_id: person.tg_user_id, kind: "private", title: person.name, live_title: null, username: person.username, access: "pending", is_approver: true, bot_present: true, first_seen_at: nowIso(), last_message_at: null, message_count: 0, tag_ids: [] });
  tg.link = null;
  tg.linkFailure = null;
  logActivity({ api_key_id: null, api_key_name: null, kind: "system", tool: null, summary: `Approvatore Telegram collegato: ${approver.name}`, ok: true, error: null, duration_ms: null, action_id: null, origin: "telegram", actor: approver.name });
  emit("telegram-linked", clone(approver));
  emitTelegram();
}

/** Executor of `telegram_send_message`: checks again, sends the approved text, stores it. */
function sendTelegramMessage(action: Action): { ok: true; result: JsonValue } | { ok: false; error: string } {
  const preview = action.preview?.type === "telegram" ? action.preview : null;
  const chat = tg.chats.find((c) => c.id === (preview?.chat_id ?? action.resource_id));
  if (!tg.bot || tg.connection.state === "unauthorized") return { ok: false, error: "the Telegram bot is not connected" };
  if (!chat || chat.access !== "allowed") return { ok: false, error: "the chat is no longer allowed by the user" };
  if (!chat.bot_present) return { ok: false, error: "the bot cannot write to this chat" };
  const id = mockId();
  tg.messages.push({ id, chat_id: chat.id, direction: "out", kind: "text", sender_name: tg.bot.name, sender_username: tg.bot.username, sender_is_bot: true, text: preview?.text ?? "", date: nowIso(), reply_to_id: null, action_id: action.id });
  emitTelegram();
  return { ok: true, result: { sent: true, chat: chat.title, message_id: 5600 + Math.floor(Math.random() * 300) } };
}

/** The bot can deliver approval messages right now. */
function telegramApprovalsLive(): boolean {
  return tg.connection.state === "online" && state.settings.telegram.enabled && tg.approvers.length > 0;
}

/** Now and then the user decides from the phone instead of the app. */
function maybeApproveFromTelegram(action: Action): void {
  if (!telegramApprovalsLive() || Math.random() > 0.4) return;
  window.setTimeout(() => {
    const approver = tg.approvers[0];
    if (!approver || action.status !== "pending" || !telegramApprovalsLive() || isUpdateBusy()) return;
    approver.last_seen_at = nowIso();
    void decideAndExecute(action, `telegram:${approver.id}`, null, approver.name).catch(() => undefined);
    emitTelegram();
  }, 7_000 + Math.random() * 5_000);
}

const TG_INCOMING: { chat: string; from: string; username: string | null; text: string }[] = [
  { chat: TG_CHAT_SITE, from: "Franco Marino", username: "franco_marino", text: "Aggiornamento: il ponteggio è montato, domani iniziamo con la facciata." },
  { chat: TG_CHAT_FAMILY, from: "Giulia Rossi", username: "giulia_r", text: "Qualcuno passa a prendere il pane tornando a casa?" },
  { chat: TG_CHAT_SITE, from: "Geom. Villa", username: "geom_villa", text: "Ho caricato il verbale del sopralluogo nella cartella condivisa." },
  { chat: TG_CHAT_FAMILY, from: "Paolo Rossi", username: null, text: "Passo io, sono di strada." },
];
let tgIncomingIndex = 0;

/** A message arrives in an allowed chat (stored) every so often; elsewhere nothing is kept. */
function scheduleTelegramMessage(): void {
  window.setTimeout(() => {
    const next = TG_INCOMING[tgIncomingIndex % TG_INCOMING.length];
    tgIncomingIndex += 1;
    const chat = tg.chats.find((c) => c.id === next.chat);
    if (tg.connection.state === "online" && chat?.access === "allowed" && chat.bot_present) {
      tg.messages.push({ id: mockId(), chat_id: chat.id, direction: "in", kind: "text", sender_name: next.from, sender_username: next.username, sender_is_bot: false, text: next.text, date: nowIso(), reply_to_id: null, action_id: null });
      emitTelegram();
    }
    scheduleTelegramMessage();
  }, 45_000 + Math.random() * 30_000);
}

/** Somebody writes to the bot for the first time: a new chat waits for the user's decision. */
function newTelegramChat(): void {
  if (tg.connection.state !== "online" || tg.chats.some((c) => c.tg_chat_id === 81220457)) return;
  tg.chats.push({ id: mockId(), tg_chat_id: 81220457, kind: "private", title: "Franco Marino", live_title: null, username: "franco_marino", access: "pending", is_approver: false, bot_present: true, first_seen_at: nowIso(), last_message_at: null, message_count: 0, tag_ids: [] });
  emitTelegram();
}

// ---------------------------------------------------------------------------------------------
// Background life: new requests, expiry, auto-approve end, a few reads.
// ---------------------------------------------------------------------------------------------

const MAX_PENDING = 12;

function scheduleIncoming(): void {
  const delay = 40_000 + Math.random() * 35_000;
  window.setTimeout(() => {
    void arrive().finally(scheduleIncoming);
  }, delay);
}

async function arrive(): Promise<void> {
  if (state.settings.server.paused) return;
  if (state.actions.filter((a) => a.status === "pending").length >= MAX_PENDING) return;
  const action = incomingAction(state.incomingIndex);
  state.incomingIndex += 1;
  action.expires_at = new Date(Date.now() + state.settings.approval.expire_hours * 3_600_000).toISOString();
  state.actions.push(action);
  logActivity({
    api_key_id: action.api_key_id,
    api_key_name: action.api_key_name,
    kind: "read",
    tool: action.tool.startsWith("mail") ? "mail_search" : "files_list",
    summary: action.tool.startsWith("mail") ? "Cerca messaggi recenti in Studio/INBOX — 12 risultati" : "Elenca src in Sito Bianchi — 9 voci",
    ok: true,
    error: null,
    duration_ms: 140,
    action_id: null,
  });
  const tool = state.tools.find((t) => t.name === action.tool);
  const key = state.apiKeys.find((k) => k.id === action.api_key_id);
  const keyAuto = key?.scopes.approval === "auto_approve";
  const alwaysAsk = key?.scopes.approval === "always_ask";
  if (!isUpdateBusy() && (keyAuto || (!alwaysAsk && (isAutoApproveActive() || tool?.approval === "auto")))) {
    await decideAndExecute(action, keyAuto ? "key" : "auto", null);
    return;
  }
  emitQueue();
  maybeApproveFromTelegram(action);
}

function sweep(): void {
  const now = Date.now();
  let changed = false;
  for (const a of state.actions) {
    if (a.status === "pending" && a.expires_at && Date.parse(a.expires_at) < now) {
      a.status = "expired";
      a.decided_by = "system";
      a.decided_at = nowIso();
      changed = true;
    }
  }
  if (changed) emitQueue();
  const until = state.settings.approval.auto_all_until;
  if (until && until !== "forever" && Date.parse(until) <= now) setAutoAll(null);
}

if (typeof window !== "undefined") {
  scheduleIncoming();
  window.setInterval(sweep, 5_000);
  // Like the app: a quiet automatic check shortly after startup.
  window.setTimeout(() => {
    if (state.settings.updates.auto_check) void runUpdateCheck("auto");
  }, 2_500);
  if (tg.fault?.state === "offline" && state.settings.telegram.enabled) retryOffline();
  scheduleTelegramMessage();
  if (telegramScenario === "ready") window.setTimeout(newTelegramChat, 25_000);
}
