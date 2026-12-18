/// <reference types="node" />
// Run with `npm test` (node's test runner, TypeScript stripped natively).
import { test } from "node:test";
import assert from "node:assert/strict";
import { OPEN_OVERLAY_SELECTOR, isModalOpen } from "./hooks.ts";

// Minimal stand-in for the DOM: the "document" holds elements as role + data-state.
function fakeRoot(elements: { role: string; state?: string }[]) {
  const selectors = OPEN_OVERLAY_SELECTOR.split(",").map((s) => s.trim());
  return {
    querySelector: (sel: string) => {
      assert.equal(sel, OPEN_OVERLAY_SELECTOR);
      return (
        elements.find((el) => selectors.some((s) => s === `[role="${el.role}"]${el.state ? `[data-state="${el.state}"]` : ""}`)) ?? null
      ) as Element | null;
    },
  };
}

test("an open Select listbox or dropdown menu pauses page shortcuts", () => {
  assert.equal(isModalOpen(fakeRoot([{ role: "listbox", state: "open" }])), true);
  assert.equal(isModalOpen(fakeRoot([{ role: "menu", state: "open" }])), true);
  assert.equal(isModalOpen(fakeRoot([{ role: "dialog", state: "open" }])), true);
});

test("the queue list (a listbox without data-state) does not pause them", () => {
  assert.equal(isModalOpen(fakeRoot([{ role: "listbox" }])), false);
  assert.equal(isModalOpen(fakeRoot([{ role: "menu", state: "closed" }])), false);
});
