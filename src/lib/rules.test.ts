/// <reference types="node" />
// Run with `npm test` (node's test runner, TypeScript stripped natively).
import { test } from "node:test";
import assert from "node:assert/strict";
import type { ActionPreview } from "@/lib/api/types";
import { isPermanentDelete, ruleRiskKey, ruleScopeKey } from "./rules.ts";

const op = (destructive_permanent: boolean): ActionPreview => ({ type: "operation", title: "Elimina", fields: [], items: [], destructive: true, destructive_permanent });

test("only the structured flag marks a permanent deletion", () => {
  assert.equal(isPermanentDelete({ preview: op(true) }), true);
  assert.equal(isPermanentDelete({ preview: op(false) }), false);
  assert.equal(isPermanentDelete({ preview: null }), false);
  assert.equal(isPermanentDelete(null), false);
});

test("rules that send mail or delete data get the extra warning", () => {
  for (const tool of ["mail_send", "mail_reply", "mail_delete", "files_delete", "telegram_send_message"]) assert.equal(ruleRiskKey(tool), `rule.risk.${tool}`);
  for (const tool of ["mail_save_draft", "files_write", "files_mkdir", "telegram_read_messages", "unknown_tool"]) assert.equal(ruleRiskKey(tool), null);
});

test("every rule describes its real breadth, unknown tools included", () => {
  assert.equal(ruleScopeKey("files_write"), "rule.scope.files_write");
  assert.equal(ruleScopeKey("telegram_send_message"), "rule.scope.telegram_send_message");
  assert.equal(ruleScopeKey("some_future_tool"), "rule.scope.other");
});
