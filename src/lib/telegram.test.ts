/// <reference types="node" />
// Run with `npm test` (node's test runner, TypeScript stripped natively).
import { test } from "node:test";
import assert from "node:assert/strict";
import type { TelegramStatus } from "@/lib/api/types";
import {
  bannerOf,
  canLink,
  connectionTone,
  duplicateTitles,
  formatLinkCode,
  formatMinSec,
  initials,
  isConfigured,
  needsAttention,
  secondsUntil,
  sortChats,
  startCommand,
  telegramScopeIncomplete,
  telegramScopeKind,
  tokenProblem,
} from "./telegram.ts";

const base: TelegramStatus = {
  connection: { state: "online", since: "2026-12-18T09:00:00.000Z" },
  bot: { id: 1, username: "flusso_demo_bot", name: "Flusso Demo", can_read_group_messages: false },
  approvers: 1,
  chats_allowed: 2,
  chats_pending: 1,
  link: null,
  link_failure: null,
  needs_review: false,
};
const withState = (connection: TelegramStatus["connection"], more: Partial<TelegramStatus> = {}): TelegramStatus => ({ ...base, connection, ...more });

test("link code is grouped and the start command is typed without spaces", () => {
  assert.equal(formatLinkCode("ABCD2345"), "ABCD 2345");
  assert.equal(formatLinkCode("abcd-2345"), "ABCD 2345");
  assert.equal(formatLinkCode("ABCD"), "ABCD");
  assert.equal(formatLinkCode(""), "");
  assert.equal(startCommand("abcd 2345"), "/start ABCD2345");
});

test("countdown never goes negative and tolerates bad input", () => {
  const now = Date.parse("2026-12-18T10:00:00.000Z");
  assert.equal(secondsUntil("2026-12-18T10:09:59.200Z", now), 600);
  assert.equal(secondsUntil("2026-12-18T09:59:00.000Z", now), 0, "an expired code shows 0, not a negative time");
  assert.equal(secondsUntil(null, now), null);
  assert.equal(secondsUntil("not a date", now), null);
  assert.equal(formatMinSec(600), "10:00");
  assert.equal(formatMinSec(65), "1:05");
  assert.equal(formatMinSec(-3), "0:00");
});

test("status dot and sidebar attention follow the connection state", () => {
  assert.equal(connectionTone(base.connection), "success");
  assert.equal(connectionTone({ state: "connecting" }), "pending");
  assert.equal(connectionTone({ state: "offline", error: "x", retry_at: null }), "pending");
  assert.equal(connectionTone({ state: "unauthorized" }), "danger");
  assert.equal(connectionTone({ state: "conflict", reason: "webhook" }), "danger");
  assert.equal(connectionTone({ state: "disabled" }), "neutral");
  assert.equal(connectionTone(undefined), "neutral");
  assert.equal(needsAttention(withState({ state: "unauthorized" })), true);
  assert.equal(needsAttention(withState({ state: "conflict", reason: "other_consumer" })), true);
  assert.equal(needsAttention(withState({ state: "offline", error: "x", retry_at: null })), false, "offline retries by itself");
  assert.equal(needsAttention(undefined), false);
  assert.equal(isConfigured(withState({ state: "not_configured" })), false);
  assert.equal(isConfigured(withState({ state: "disabled" })), true);
  assert.equal(isConfigured(undefined), false);
});

test("one banner at a time, most urgent first", () => {
  assert.equal(bannerOf(base), null);
  assert.equal(bannerOf(withState({ state: "not_configured" })), null);
  assert.equal(bannerOf(withState({ state: "unauthorized" }, { needs_review: true })), "unauthorized");
  assert.equal(bannerOf(withState({ state: "conflict", reason: "webhook" })), "webhook");
  assert.equal(bannerOf(withState({ state: "conflict", reason: "other_consumer" })), "other_consumer");
  assert.equal(bannerOf(withState({ state: "disabled" }, { needs_review: true })), "review", "review explains why the bot is off");
  assert.equal(bannerOf(withState({ state: "disabled" })), "disabled");
  assert.equal(bannerOf(withState({ state: "offline", error: "x", retry_at: null })), "offline");
  assert.equal(bannerOf(withState({ state: "stopped" })), "stopped");
  assert.equal(bannerOf({ ...base, approvers: 0 }), "no_approvers");
  assert.equal(bannerOf(undefined), null);
});

test("linking needs an online bot and a free approver slot", () => {
  assert.equal(canLink(base), true);
  assert.equal(canLink({ ...base, approvers: 5 }), false);
  assert.equal(canLink(withState({ state: "offline", error: "x", retry_at: null })), false);
  assert.equal(canLink(undefined), false);
});

test("token shape is checked locally", () => {
  assert.equal(tokenProblem(""), "empty");
  assert.equal(tokenProblem("   "), "empty");
  assert.equal(tokenProblem("123456789:AAFakeTokenForTests_0123456789abcdefg"), null);
  assert.equal(tokenProblem("  123456789:AAFakeTokenForTests_0123456789abcdefg \n"), null, "pasted with spaces around");
  assert.equal(tokenProblem("123456789:AAFake Token ForTests_0123456789abcdefg"), "spaces");
  assert.equal(tokenProblem("flusso_demo_bot"), "shape");
  assert.equal(tokenProblem("123456789:short"), "shape");
});

test("key scope: read and send are separate, and chats alone grant nothing", () => {
  assert.equal(telegramScopeKind(undefined), "none");
  assert.equal(telegramScopeKind({ chats: { mode: "none" }, read: true, send: true }), "none");
  assert.equal(telegramScopeKind({ chats: { mode: "all" }, read: false, send: false }), "none");
  assert.equal(telegramScopeKind({ chats: { mode: "all" }, read: true, send: false }), "read");
  assert.equal(telegramScopeKind({ chats: { mode: "only", ids: ["a"] }, read: false, send: true }), "send");
  assert.equal(telegramScopeKind({ chats: { mode: "tags", ids: ["t"] }, read: true, send: true }), "read_send");
  assert.equal(telegramScopeIncomplete({ chats: { mode: "all" }, read: false, send: false }), true);
  assert.equal(telegramScopeIncomplete({ chats: { mode: "none" }, read: false, send: false }), false);
  assert.equal(telegramScopeIncomplete({ chats: { mode: "all" }, read: true, send: false }), false);
});

test("chats sort by latest message, then by title; initials survive emoji and symbols", () => {
  const sorted = sortChats([
    { title: "Zeta", last_message_at: null },
    { title: "Alfa", last_message_at: null },
    { title: "Vecchia", last_message_at: "2026-12-01T10:00:00.000Z" },
    { title: "Nuova", last_message_at: "2026-12-18T10:00:00.000Z" },
  ]).map((c) => c.title);
  assert.deepEqual(sorted, ["Nuova", "Vecchia", "Alfa", "Zeta"]);
  assert.equal(initials("Famiglia Rossi"), "FR");
  assert.equal(initials("Cantiere via Nizza"), "CN");
  assert.equal(initials("Laura"), "LA");
  assert.equal(initials("🏗️ Cantiere"), "CA");
  assert.equal(initials("  "), "?");
});

test("chats with the same name are marked, whatever the case", () => {
  const chats = [
    { id: "a", title: "Mamma" },
    { id: "b", title: " mamma " },
    { id: "c", title: "Lavoro" },
  ];
  assert.deepEqual([...duplicateTitles(chats)].sort(), ["a", "b"]);
  assert.equal(duplicateTitles(chats.slice(1)).size, 0);
});
