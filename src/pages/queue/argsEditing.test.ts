/// <reference types="node" />
// Run with `npm test` (node's test runner, TypeScript stripped natively).
import { test } from "node:test";
import assert from "node:assert/strict";
import { TELEGRAM_TEXT_MAX, changedKeys, editorKind, isTransientError, textLength, withEditedBody, type JsonObject } from "./argsEditing.ts";

const original: JsonObject = { account: "lavoro", to: ["a@b.it"], subject: "Preventivo", body: "Totale 1.200 €", body_html: "<p>Totale 1.200 €</p>" };

test("editing the text drops the HTML version the editor cannot change", () => {
  const next = withEditedBody(original, original, "body", "Totale 1.000 €");
  assert.equal(next.body, "Totale 1.000 €");
  assert.equal("body_html" in next, false);
  assert.deepEqual(changedKeys(original, next).sort(), ["body", "body_html"]);
});

test("going back to the original text restores the HTML version", () => {
  const edited = withEditedBody(original, original, "body", "Totale 1.000 €");
  const back = withEditedBody(original, edited, "body", "Totale 1.200 €");
  assert.equal(back.body_html, original.body_html);
  assert.deepEqual(changedKeys(original, back), []);
});

test("without an HTML version only the text changes", () => {
  const plain: JsonObject = { account: "lavoro", subject: "Ciao", body: "a" };
  assert.deepEqual(withEditedBody(plain, plain, "body", "b"), { account: "lavoro", subject: "Ciao", body: "b" });
});

test("network and timeout preview errors are not 'invalid arguments'", () => {
  assert.equal(isTransientError({ code: "timeout", message: "IMAP did not answer" }), true);
  assert.equal(isTransientError({ code: "network", message: "connection reset" }), true);
  assert.equal(isTransientError({ code: "invalid_input", message: "subject is empty" }), false);
  assert.equal(isTransientError({ code: "path_escapes_root", message: "../x" }), false);
  assert.equal(isTransientError(new Error("boom")), false);
});

test("a Telegram message gets the text editor, anything odd falls back to JSON", () => {
  assert.equal(editorKind("telegram_send_message", { chat: "Famiglia", text: "Ciao" }), "telegram");
  assert.equal(editorKind("telegram_send_message", { chat: "Famiglia" }), "json");
  assert.equal(editorKind("telegram_send_message", "Ciao"), "json");
  assert.equal(editorKind("telegram_read_messages", { chat: "Famiglia", text: "x" }), "json");
  assert.equal(editorKind("mail_send", { to: ["a@b.it"], body: "x" }), "email");
});

test("Telegram text is counted in UTF-16 units, like Telegram does", () => {
  assert.equal(textLength("ciao"), 4);
  assert.equal(textLength("àè"), 2);
  assert.equal(textLength("🐈"), 2);
  assert.equal(textLength("x".repeat(TELEGRAM_TEXT_MAX)), 4096);
  // 3000 emoji look short by code point but are 6000 units: over the limit
  assert.ok(textLength("😀".repeat(3000)) > TELEGRAM_TEXT_MAX);
  assert.equal(textLength("😀".repeat(2048)), TELEGRAM_TEXT_MAX);
});
