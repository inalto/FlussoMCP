/**
 * React Query hooks for every resource. Pages only need these: data stays fresh because
 * `useApiEvents()` (mounted once in App) turns backend events into cache updates.
 *
 * Reads:    useSettings(), useActions(filter), useTags(), …
 * Writes:   useApiMutation("tag_create") — typed by command name, invalidates what it touches.
 */
import { useEffect } from "react";
import {
  keepPreviousData,
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
  type QueryClient,
  type UseMutationOptions,
} from "@tanstack/react-query";
import { invoke, listen, type FlussoApiError } from "./index";
import type { CommandArgs, CommandName, CommandResult } from "./commands";
import type { Action, ActionFilter, ActivityFilter, Page, ServerInfo, Settings, TelegramStatus, UpdateStatus } from "./types";

// ---------------------------------------------------------------------------------------------
// Query keys
// ---------------------------------------------------------------------------------------------

export const qk = {
  actions: ["actions"] as const,
  actionsList: (filter: ActionFilter) => ["actions", "list", filter] as const,
  actionsInfinite: (filter: ActionFilter) => ["actions", "infinite", filter] as const,
  action: (id: string) => ["actions", "one", id] as const,
  actionCounts: ["action-counts"] as const,
  activity: ["activity"] as const,
  activityList: (filter: ActivityFilter) => ["activity", "list", filter] as const,
  activityInfinite: (filter: ActivityFilter) => ["activity", "infinite", filter] as const,
  mailAccounts: ["mail-accounts"] as const,
  mailAccount: (id: string) => ["mail-accounts", id] as const,
  categories: ["categories"] as const,
  folders: ["folders"] as const,
  folder: (id: string) => ["folders", id] as const,
  tools: ["tools"] as const,
  autoRules: ["auto-rules"] as const,
  guidelines: ["guidelines"] as const,
  guidelinesPreview: (apiKeyId: string | null, tagIds: string[] | null) => ["guidelines-preview", apiKeyId, tagIds] as const,
  tags: ["tags"] as const,
  apiKeys: ["api-keys"] as const,
  serverInfo: ["server-info"] as const,
  settings: ["settings"] as const,
  backups: ["backups"] as const,
  appInfo: ["app-info"] as const,
  updateStatus: ["update-status"] as const,
  telegram: ["telegram"] as const,
  telegramStatus: ["telegram", "status"] as const,
  telegramApprovers: ["telegram", "approvers"] as const,
  telegramChats: ["telegram", "chats"] as const,
  telegramMessages: (chatId: string) => ["telegram", "messages", chatId] as const,
};

type QueryKeyRoot = readonly unknown[];

// ---------------------------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------------------------

export function useSettings() {
  return useQuery({ queryKey: qk.settings, queryFn: () => invoke("settings_get"), staleTime: Infinity });
}

export function useServerInfo() {
  return useQuery({ queryKey: qk.serverInfo, queryFn: () => invoke("server_info"), staleTime: 30_000 });
}

/** Live server status (from `server_info`, kept fresh by `server-status` events). */
export function useServerStatus() {
  const info = useServerInfo();
  return { ...info, data: info.data?.status };
}

export function useActionCounts() {
  return useQuery({ queryKey: qk.actionCounts, queryFn: () => invoke("action_counts"), staleTime: Infinity });
}

export function useActions(filter: ActionFilter, options?: { enabled?: boolean }) {
  return useQuery({
    queryKey: qk.actionsList(filter),
    queryFn: () => invoke("actions_list", { filter }),
    placeholderData: keepPreviousData,
    enabled: options?.enabled ?? true,
  });
}

/** Paged list ("load more"); `pageSize` defaults to 50. */
export function useInfiniteActions(filter: ActionFilter, pageSize = 50, options?: { enabled?: boolean }) {
  return useInfiniteQuery({
    queryKey: qk.actionsInfinite({ ...filter, limit: pageSize }),
    queryFn: ({ pageParam }) => invoke("actions_list", { filter: { ...filter, limit: pageSize, offset: pageParam } }),
    initialPageParam: 0,
    getNextPageParam: (last: Page<Action>) => (last.offset + last.items.length < last.total ? last.offset + last.items.length : undefined),
    placeholderData: keepPreviousData,
    enabled: options?.enabled ?? true,
  });
}

export function useAction(id: string | null | undefined) {
  return useQuery({
    queryKey: qk.action(id ?? ""),
    queryFn: () => invoke("action_get", { id: id as string }),
    enabled: !!id,
  });
}

export function useActivity(filter: ActivityFilter) {
  return useQuery({
    queryKey: qk.activityList(filter),
    queryFn: () => invoke("activity_list", { filter }),
    placeholderData: keepPreviousData,
  });
}

export function useInfiniteActivity(filter: ActivityFilter, pageSize = 100) {
  return useInfiniteQuery({
    queryKey: qk.activityInfinite({ ...filter, limit: pageSize }),
    queryFn: ({ pageParam }) => invoke("activity_list", { filter: { ...filter, limit: pageSize, offset: pageParam } }),
    initialPageParam: 0,
    getNextPageParam: (last) => (last.offset + last.items.length < last.total ? last.offset + last.items.length : undefined),
    placeholderData: keepPreviousData,
  });
}

export function useMailAccounts() {
  return useQuery({ queryKey: qk.mailAccounts, queryFn: () => invoke("mail_accounts_list") });
}

export function useCategories() {
  return useQuery({ queryKey: qk.categories, queryFn: () => invoke("categories_list") });
}

export function useFolders() {
  return useQuery({ queryKey: qk.folders, queryFn: () => invoke("folders_list") });
}

export function useTools() {
  return useQuery({ queryKey: qk.tools, queryFn: () => invoke("tools_list"), staleTime: 60_000 });
}

export function useAutoRules() {
  return useQuery({ queryKey: qk.autoRules, queryFn: () => invoke("auto_rules_list") });
}

export function useGuidelines() {
  return useQuery({ queryKey: qk.guidelines, queryFn: () => invoke("guidelines_list") });
}

export function useGuidelinesPreview(apiKeyId: string | null, tagIds: string[] | null) {
  return useQuery({
    queryKey: qk.guidelinesPreview(apiKeyId, tagIds),
    queryFn: () => invoke("guidelines_preview", { api_key_id: apiKeyId, tag_ids: tagIds }),
    placeholderData: keepPreviousData,
  });
}

export function useTags() {
  return useQuery({ queryKey: qk.tags, queryFn: () => invoke("tags_list"), staleTime: 60_000 });
}

export function useApiKeys() {
  return useQuery({ queryKey: qk.apiKeys, queryFn: () => invoke("api_keys_list") });
}

export function useBackups() {
  return useQuery({ queryKey: qk.backups, queryFn: () => invoke("backups_list") });
}

export function useAppInfo() {
  return useQuery({ queryKey: qk.appInfo, queryFn: () => invoke("app_info"), staleTime: 60_000 });
}

/** Updater state, kept fresh by `update-status` events. */
export function useUpdateStatus() {
  return useQuery({ queryKey: qk.updateStatus, queryFn: () => invoke("update_status"), staleTime: Infinity });
}

/** Bot connection, counts and the link code being waited for; kept fresh by `telegram-status`. */
export function useTelegramStatus() {
  return useQuery({ queryKey: qk.telegramStatus, queryFn: () => invoke("telegram_status"), staleTime: Infinity });
}

export function useTelegramApprovers(options?: { enabled?: boolean }) {
  return useQuery({ queryKey: qk.telegramApprovers, queryFn: () => invoke("telegram_approvers_list"), enabled: options?.enabled ?? true });
}

export function useTelegramChats(options?: { enabled?: boolean }) {
  return useQuery({ queryKey: qk.telegramChats, queryFn: () => invoke("telegram_chats_list"), enabled: options?.enabled ?? true });
}

/** What the AI can read of one chat: the latest `limit` stored messages, oldest first. */
export function useTelegramMessages(chatId: string | null | undefined, limit = 100) {
  return useQuery({
    queryKey: [...qk.telegramMessages(chatId ?? ""), limit],
    queryFn: () => invoke("telegram_messages_list", { chat_id: chatId as string, limit }),
    enabled: !!chatId,
    placeholderData: keepPreviousData,
  });
}

// ---------------------------------------------------------------------------------------------
// Mutations
// ---------------------------------------------------------------------------------------------

/** What each command changes. Used to invalidate caches after success. */
const INVALIDATES: Partial<Record<CommandName, QueryKeyRoot[]>> = {
  action_approve: [qk.actions, qk.actionCounts, qk.activity],
  action_reject: [qk.actions, qk.actionCounts],
  action_edit_approve: [qk.actions, qk.actionCounts, qk.activity],
  actions_approve_bulk: [qk.actions, qk.actionCounts, qk.activity],
  actions_reject_bulk: [qk.actions, qk.actionCounts],
  action_create_rule: [qk.actions, qk.actionCounts, qk.autoRules, qk.activity],
  auto_approve_set: [qk.settings],
  server_set_paused: [qk.serverInfo, qk.settings],
  mail_account_create: [qk.mailAccounts, qk.tags],
  mail_account_update: [qk.mailAccounts, qk.tags],
  mail_account_set_enabled: [qk.mailAccounts],
  mail_account_delete: [qk.mailAccounts, qk.tags, qk.autoRules],
  mail_account_test: [qk.mailAccounts],
  category_create: [qk.categories],
  category_update: [qk.categories],
  category_delete: [qk.categories],
  categories_reorder: [qk.categories],
  folder_create: [qk.folders, qk.tags],
  folder_update: [qk.folders, qk.tags],
  folder_set_enabled: [qk.folders],
  folder_delete: [qk.folders, qk.tags, qk.autoRules],
  tool_update: [qk.tools],
  auto_rule_update: [qk.autoRules],
  auto_rule_set_enabled: [qk.autoRules],
  auto_rule_delete: [qk.autoRules],
  guideline_create: [qk.guidelines, qk.tags, ["guidelines-preview"]],
  guideline_update: [qk.guidelines, qk.tags, ["guidelines-preview"]],
  guideline_set_enabled: [qk.guidelines, ["guidelines-preview"]],
  guideline_delete: [qk.guidelines, qk.tags, ["guidelines-preview"]],
  guidelines_reorder: [qk.guidelines, ["guidelines-preview"]],
  tag_create: [qk.tags],
  tag_update: [qk.tags],
  tag_delete: [qk.tags, qk.tools, qk.mailAccounts, qk.folders, qk.guidelines, qk.telegramChats, ["guidelines-preview"]],
  tags_set_for_target: [qk.tags, qk.tools, qk.mailAccounts, qk.folders, qk.guidelines, qk.telegramChats, ["guidelines-preview"]],
  api_key_create: [qk.apiKeys],
  api_key_update: [qk.apiKeys, ["guidelines-preview"]],
  // Revoking or deleting a key cancels its pending actions.
  api_key_revoke: [qk.apiKeys, qk.actions, qk.actionCounts],
  api_key_delete: [qk.apiKeys, qk.autoRules, qk.actions, qk.actionCounts],
  server_restart: [qk.serverInfo],
  // `telegram_enabled` starts or stops the bot.
  settings_update: [qk.settings, qk.serverInfo, qk.telegramStatus],
  config_import_apply: [
    qk.settings,
    qk.tags,
    qk.mailAccounts,
    qk.categories,
    qk.folders,
    qk.apiKeys,
    qk.tools,
    qk.autoRules,
    qk.guidelines,
    qk.telegram,
    ["guidelines-preview"],
  ],
  backup_now: [qk.backups],
  backup_restore: [qk.appInfo],
  backup_restore_cancel: [qk.appInfo],
  update_skip_version: [qk.settings],
  telegram_connect: [qk.telegram],
  // Forgetting the bot also drops the chats from tags, rules and key scopes.
  telegram_disconnect: [qk.telegram, qk.tags, qk.autoRules, qk.apiKeys],
  telegram_link_start: [qk.telegramStatus],
  telegram_link_cancel: [qk.telegramStatus],
  telegram_approver_revoke: [qk.telegramApprovers, qk.telegramStatus],
  telegram_chat_set_access: [qk.telegram],
  telegram_chat_delete: [qk.telegram, qk.tags, qk.autoRules],
  telegram_messages_clear: [qk.telegram],
};

/** Commands whose result is the new Telegram status. */
const TELEGRAM_STATUS_COMMANDS: ReadonlySet<CommandName> = new Set(["telegram_connect", "telegram_disconnect"]);

/**
 * Commands whose result is the new updater state. Not `update_install`: it returns as the
 * download starts, and its reply can arrive after `update-status` events that are newer (Tauri
 * does not order replies and events), e.g. an immediate download error, which the stale
 * "downloading" reply would hide behind a dialog that cannot be closed. During an install the
 * events are the only source of truth.
 */
const UPDATE_COMMANDS: ReadonlySet<CommandName> = new Set(["update_check", "update_skip_version", "update_dismiss"]);

export function invalidateFor(client: QueryClient, name: CommandName): Promise<void> {
  const keys = INVALIDATES[name] ?? [];
  return Promise.all(keys.map((queryKey) => client.invalidateQueries({ queryKey }))).then(() => undefined);
}

/**
 * Typed mutation for any command:
 * `const create = useApiMutation("tag_create"); create.mutate({ input })`.
 * Related queries are invalidated on success; pass React Query options to add onSuccess etc.
 */
export function useApiMutation<K extends CommandName>(
  name: K,
  options?: Omit<UseMutationOptions<CommandResult<K>, FlussoApiError, CommandArgs<K>>, "mutationFn">,
) {
  const client = useQueryClient();
  return useMutation<CommandResult<K>, FlussoApiError, CommandArgs<K>>({
    ...options,
    mutationFn: (args: CommandArgs<K>) => (invoke as (n: K, a: CommandArgs<K>) => Promise<CommandResult<K>>)(name, args),
    onSuccess: async (data, variables, onMutateResult, context) => {
      if (name === "settings_update" || name === "auto_approve_set") {
        client.setQueryData(qk.settings, data as Settings);
      }
      if (UPDATE_COMMANDS.has(name)) {
        client.setQueryData(qk.updateStatus, data as UpdateStatus);
      }
      if (TELEGRAM_STATUS_COMMANDS.has(name)) {
        client.setQueryData(qk.telegramStatus, data as TelegramStatus);
      }
      await options?.onSuccess?.(data, variables, onMutateResult, context);
      void invalidateFor(client, name);
    },
  });
}

// Convenient named mutations for the queue (used across the shell and the queue page).
export const useApproveAction = () => useApiMutation("action_approve");
export const useRejectAction = () => useApiMutation("action_reject");
export const useEditApproveAction = () => useApiMutation("action_edit_approve");
export const useApproveBulk = () => useApiMutation("actions_approve_bulk");
export const useRejectBulk = () => useApiMutation("actions_reject_bulk");
export const useCreateRuleFromAction = () => useApiMutation("action_create_rule");
export const useSetAutoApprove = () => useApiMutation("auto_approve_set");
export const useSetServerPaused = () => useApiMutation("server_set_paused");
export const useUpdateSettings = () => useApiMutation("settings_update");

// ---------------------------------------------------------------------------------------------
// Events -> cache
// ---------------------------------------------------------------------------------------------

/** Mount once (App). Keeps every cache in sync with backend events. */
export function useApiEvents(): void {
  const client = useQueryClient();
  useEffect(() => {
    const offs = [
      listen("queue-changed", (counts) => {
        client.setQueryData(qk.actionCounts, counts);
        void client.invalidateQueries({ queryKey: qk.actions });
      }),
      listen("activity-added", () => {
        void client.invalidateQueries({ queryKey: qk.activity });
      }),
      listen("server-status", (status) => {
        client.setQueryData<ServerInfo>(qk.serverInfo, (old) => (old ? { ...old, status } : old));
        void client.invalidateQueries({ queryKey: qk.serverInfo });
      }),
      listen("settings-changed", (settings) => {
        client.setQueryData(qk.settings, settings);
      }),
      listen("update-status", (status) => {
        client.setQueryData(qk.updateStatus, status);
      }),
      listen("telegram-status", (status) => {
        client.setQueryData(qk.telegramStatus, status);
        // The same event announces new approvers, new chats and new messages.
        void client.invalidateQueries({ queryKey: qk.telegramApprovers });
        void client.invalidateQueries({ queryKey: qk.telegramChats });
        void client.invalidateQueries({ queryKey: ["telegram", "messages"] });
      }),
      listen("telegram-linked", () => {
        void client.invalidateQueries({ queryKey: qk.telegramApprovers });
      }),
    ];
    return () => offs.forEach((off) => off());
  }, [client]);
}
