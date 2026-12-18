/// <reference types="node" />
// Run with `npm test` (node's test runner, TypeScript stripped natively).
import { test } from "node:test";
import assert from "node:assert/strict";
import type { ConnectionTestResult } from "@/lib/api/types";
import { splitResult } from "./testResult.ts";

const failed = (message: string): ConnectionTestResult => ({ ok: false, message, latency_ms: 120, details: [], error_code: "auth_failed" });

test("both protocols rejected: both lines fail with their own error", () => {
  const r = splitResult(failed("authentication failed: IMAP: LOGIN rejected; SMTP: SMTP: 535 bad credentials"), true);
  assert.deepEqual(r.imap, { state: "fail", text: "authentication failed: LOGIN rejected" });
  assert.deepEqual(r.smtp, { state: "fail", text: "SMTP: 535 bad credentials" });
});

test("only IMAP failed: SMTP was tested alongside and passed", () => {
  const r = splitResult(failed("authentication failed: IMAP: LOGIN rejected"), true);
  assert.equal(r.imap.state, "fail");
  assert.equal(r.smtp.state, "ok");
});

test("only IMAP failed with sending off: SMTP not checked", () => {
  const r = splitResult(failed("authentication failed: IMAP: LOGIN rejected"), false);
  assert.equal(r.smtp.state, "skipped");
});

test("only SMTP failed: IMAP passed", () => {
  const r = splitResult(failed("network error: SMTP: SMTP TLS error: handshake"), true);
  assert.equal(r.imap.state, "ok");
  assert.deepEqual(r.smtp, { state: "fail", text: "network error: SMTP: SMTP TLS error: handshake" });
});

test("failure before any server was reached: SMTP not checked", () => {
  const r = splitResult(failed("credential problem: no password stored"), true);
  assert.equal(r.imap.state, "fail");
  assert.equal(r.smtp.state, "skipped");
});

test("success keeps the per-protocol details", () => {
  const r = splitResult({ ok: true, message: "ok", latency_ms: 80, details: ["IMAP ok (TLS)", "SMTP ok (TLS)"], error_code: null }, true);
  assert.deepEqual(r.imap, { state: "ok", text: "IMAP ok (TLS)" });
  assert.deepEqual(r.smtp, { state: "ok", text: "SMTP ok (TLS)" });
});
