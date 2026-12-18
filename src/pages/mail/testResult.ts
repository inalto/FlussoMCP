import type { ConnectionTestResult } from "@/lib/api/types";

export interface TestLine {
  state: "ok" | "fail" | "skipped";
  text: string;
}

// The backend tests IMAP and SMTP at the same time and, on failure, tags the message with the
// protocol that failed: "…IMAP: <error>", "…SMTP: <error>" or "…IMAP: <a>; SMTP: <b>".
const IMAP_MARK = /\bIMAP: /;
const SMTP_MARK = /\bSMTP: /;
const MARK_LEN = "IMAP: ".length;

/** Splits a combined test result into a line for IMAP and one for SMTP. */
export function splitResult(r: ConnectionTestResult, canSend: boolean): { imap: TestLine; smtp: TestLine } {
  const find = (re: RegExp) => r.details.find((d) => re.test(d));
  const imapDetail = find(/^imap/i);
  const smtpDetail = find(/^smtp/i);
  const notSent: TestLine = { state: "skipped", text: "" };
  if (r.ok) {
    return {
      imap: { state: "ok", text: imapDetail ?? r.message },
      smtp: canSend ? { state: "ok", text: smtpDetail ?? r.message } : notSent,
    };
  }
  const msg = r.message;
  const im = msg.search(IMAP_MARK);
  const sm = msg.search(SMTP_MARK);
  if (im >= 0 && sm > im) {
    // Both failed. The leading kind ("authentication failed: ") is the IMAP error's.
    const imapText = `${msg.slice(0, im)}${msg.slice(im + MARK_LEN, sm)}`.replace(/;\s*$/, "").trim();
    return { imap: { state: "fail", text: imapText }, smtp: { state: "fail", text: msg.slice(sm + MARK_LEN).trim() } };
  }
  if (sm >= 0 && im < 0) {
    // Only SMTP failed: IMAP was tested alongside and passed.
    return { imap: { state: "ok", text: imapDetail ?? "" }, smtp: { state: "fail", text: msg } };
  }
  if (im >= 0) {
    // Only IMAP failed: SMTP was tested alongside and passed (unless sending is off).
    return { imap: { state: "fail", text: msg }, smtp: canSend ? { state: "ok", text: smtpDetail ?? "" } : notSent };
  }
  // Failed before reaching either server (e.g. a missing password): neither was checked.
  return { imap: { state: "fail", text: msg }, smtp: notSent };
}
