/// <reference types="node" />
// Run with `npm test` (node's test runner, TypeScript stripped natively).
import { test } from "node:test";
import assert from "node:assert/strict";
import { MAIL_PRESETS, oauthOnlyHost } from "./presets.ts";

test("no preset points at a server that needs OAuth", () => {
  for (const p of MAIL_PRESETS) {
    assert.equal(oauthOnlyHost(p.imap_host), false, p.id);
    assert.equal(oauthOnlyHost(p.smtp_host), false, p.id);
  }
});

test("Microsoft OAuth-only servers are recognised", () => {
  assert.equal(oauthOnlyHost(" Outlook.Office365.com "), true);
  assert.equal(oauthOnlyHost("smtp-mail.outlook.com"), true);
  assert.equal(oauthOnlyHost("imaps.aruba.it"), false);
});
