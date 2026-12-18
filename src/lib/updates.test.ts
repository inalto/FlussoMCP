/// <reference types="node" />
// Run with `npm test` (node's test runner, TypeScript stripped natively).
import { test } from "node:test";
import assert from "node:assert/strict";
import type { UpdateStatus } from "@/lib/api/types";
import {
  FIELD_QUIET_MS,
  isInstalling,
  isTextEntry,
  offeredVersion,
  paletteOpensDialog,
  parseInline,
  parseReleaseNotes,
  progressFraction,
  progressPercent,
  shouldAutoOpen,
  showsAffordance,
  TYPING_QUIET_MS,
  userIsBusy,
} from "./updates.ts";

const available: UpdateStatus = { state: "available", version: "0.2.0", current_version: "0.1.0", notes: null, pub_date: null };
const unsupported: UpdateStatus = { ...available, state: "unsupported", reason: "deb", release_url: "https://example.org" };

test("offered version and installing states", () => {
  assert.equal(offeredVersion(available), "0.2.0");
  assert.equal(offeredVersion({ state: "downloading", version: "0.2.0", downloaded: 1, total: null }), "0.2.0");
  assert.equal(offeredVersion({ state: "error", message: "x", version: null }), null);
  assert.equal(offeredVersion({ state: "idle" }), null);
  assert.equal(offeredVersion(undefined), null);
  assert.equal(isInstalling({ state: "ready", version: "0.2.0" }), true);
  assert.equal(isInstalling({ state: "installing", version: "0.2.0" }), true);
  assert.equal(isInstalling(available), false);
});

test("the affordance shows for an announced release only", () => {
  assert.equal(showsAffordance(available), true);
  assert.equal(showsAffordance(unsupported), true);
  assert.equal(showsAffordance({ state: "error", message: "x", version: "0.2.0" }), true);
  assert.equal(showsAffordance({ state: "error", message: "x", version: null }), false, "a failed check is not an update");
  assert.equal(showsAffordance({ state: "up_to_date", checked_at: "2026-01-01T00:00:00.000Z", current_version: "0.1.0" }), false);
  assert.equal(showsAffordance({ state: "checking" }), false);
});

test("progress is bounded and unknown sizes stay unknown", () => {
  assert.equal(progressFraction(50, 200), 0.25);
  assert.equal(progressFraction(300, 200), 1);
  assert.equal(progressFraction(10, null), null);
  assert.equal(progressFraction(10, 0), null);
  assert.equal(progressPercent(199, 200), "99%");
  assert.equal(progressPercent(200, 200), "100%");
  assert.equal(progressPercent(1, undefined), null);
});

test("the dialog opens once per version and never over another modal", () => {
  assert.equal(shouldAutoOpen(available, new Set(), false), true);
  assert.equal(shouldAutoOpen(available, new Set(["0.2.0"]), false), false, "not again after Later in the same run");
  assert.equal(shouldAutoOpen(available, new Set(["0.1.5"]), false), true);
  assert.equal(shouldAutoOpen(available, new Set(), true), false);
  assert.equal(shouldAutoOpen(unsupported, new Set(), false), true);
  assert.equal(shouldAutoOpen({ state: "downloading", version: "0.2.0", downloaded: 0, total: null }, new Set(), false), false);
  assert.equal(shouldAutoOpen(null, new Set(), false), false);
});

test("release notes are parsed into safe blocks", () => {
  const blocks = parseReleaseNotes("## Novità\r\n- **Flusso** più veloce\n- usa `npm`\n\nTesto su\ndue righe con [link](https://x.y) e <b>html</b>\n\n---\n1. primo");
  assert.deepEqual(blocks, [
    { kind: "heading", parts: [{ kind: "text", text: "Novità" }] },
    {
      kind: "list",
      items: [
        [
          { kind: "strong", text: "Flusso" },
          { kind: "text", text: " più veloce" },
        ],
        [
          { kind: "text", text: "usa " },
          { kind: "code", text: "npm" },
        ],
      ],
    },
    { kind: "paragraph", parts: [{ kind: "text", text: "Testo su due righe con link e html" }] },
    { kind: "list", items: [[{ kind: "text", text: "primo" }]] },
  ]);
  assert.deepEqual(parseReleaseNotes(null), []);
  assert.deepEqual(parseReleaseNotes("   \n\n"), []);
});

test("inline parsing drops tags and keeps plain text", () => {
  assert.deepEqual(parseInline('<img src=x onerror="alert(1)">ciao'), [{ kind: "text", text: "ciao" }]);
  assert.deepEqual(parseInline("a **b** c"), [
    { kind: "text", text: "a " },
    { kind: "strong", text: "b" },
    { kind: "text", text: " c" },
  ]);
});

test("the dialog waits while the user types or works with the keyboard", () => {
  assert.equal(isTextEntry({ tagName: "INPUT", type: "search" }), true);
  assert.equal(isTextEntry({ tagName: "input" }), true, "default type is text");
  assert.equal(isTextEntry({ tagName: "TEXTAREA" }), true);
  assert.equal(isTextEntry({ tagName: "DIV", isContentEditable: true }), true);
  assert.equal(isTextEntry({ tagName: "INPUT", type: "checkbox" }), false);
  assert.equal(isTextEntry({ tagName: "BUTTON" }), false);
  assert.equal(isTextEntry(null), false);
  const now = 100_000;
  assert.equal(userIsBusy({ tagName: "BODY" }, now - TYPING_QUIET_MS - 1, now), false);
  assert.equal(userIsBusy({ tagName: "BODY" }, now - 500, now), true, "a key pressed just now");
  assert.equal(userIsBusy({ tagName: "INPUT" }, now - 10_000, now), true, "a pause while typing in a field");
  assert.equal(userIsBusy({ tagName: "INPUT" }, now - FIELD_QUIET_MS - 1, now), false, "a field left focused does not block for ever");
});

test("the palette checks unless a release is announced or installing", () => {
  assert.equal(paletteOpensDialog(available), true);
  assert.equal(paletteOpensDialog(unsupported), true);
  assert.equal(paletteOpensDialog({ state: "downloading", version: "0.2.0", downloaded: 0, total: null }), true);
  assert.equal(paletteOpensDialog({ state: "error", message: "x", version: "0.2.0" }), false, "after a failed install a newer release can be found");
  assert.equal(paletteOpensDialog({ state: "idle" }), false);
  assert.equal(paletteOpensDialog(undefined), false);
});
