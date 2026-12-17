//! Safe construction of IMAP SEARCH criteria from a [`MailQuery`].
//!
//! User supplied strings are never concatenated raw: they become IMAP quoted strings
//! (backslash and double quote escaped; CR, LF, NUL and other control characters rejected),
//! so a value can never terminate the argument or inject another command.

use chrono::{Datelike, NaiveDate};
use flusso_core::backend::{BackendError, BackendResult, MailQuery};

/// Hard cap on results (the trait says backends cap at 200).
pub const MAX_RESULTS: u32 = 200;
/// Used when the caller passes `limit = 0`.
pub const DEFAULT_RESULTS: u32 = 50;
/// Longest accepted search string.
const MAX_TERM_CHARS: usize = 256;

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Result of [`build_criteria`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchCriteria {
    /// Full argument of `UID SEARCH` (including the `CHARSET UTF-8` prefix when needed).
    pub command_args: String,
}

/// Quotes a string as an IMAP quoted-string, rejecting anything that cannot be represented safely.
pub fn quote_imap_string(value: &str) -> BackendResult<String> {
    if value.chars().count() > MAX_TERM_CHARS {
        return Err(BackendError::InvalidInput(format!("search text longer than {MAX_TERM_CHARS} characters")));
    }
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\t' => out.push(' '),
            c if c.is_control() => {
                return Err(BackendError::InvalidInput("search text contains control characters".into()));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(out)
}

/// `1-Feb-2026` (always English month names, as the protocol requires).
pub fn imap_date(d: NaiveDate) -> String {
    format!("{}-{}-{}", d.day(), MONTHS[d.month0() as usize], d.year())
}

fn term(opt: &Option<String>) -> Option<&str> {
    opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Builds the arguments for `UID SEARCH`.
pub fn build_criteria(q: &MailQuery) -> BackendResult<SearchCriteria> {
    let mut keys: Vec<String> = Vec::new();
    let mut non_ascii = false;
    let mut push_str_key = |key: &str, value: &str| -> BackendResult<()> {
        non_ascii |= !value.is_ascii();
        keys.push(format!("{key} {}", quote_imap_string(value)?));
        Ok(())
    };
    if let Some(v) = term(&q.from) {
        push_str_key("FROM", v)?;
    }
    if let Some(v) = term(&q.to) {
        push_str_key("TO", v)?;
    }
    if let Some(v) = term(&q.subject) {
        push_str_key("SUBJECT", v)?;
    }
    if let Some(v) = term(&q.text) {
        push_str_key("TEXT", v)?;
    }
    if let Some(d) = q.since {
        keys.push(format!("SINCE {}", imap_date(d)));
    }
    if let Some(d) = q.before {
        keys.push(format!("BEFORE {}", imap_date(d)));
    }
    if q.unseen_only {
        keys.push("UNSEEN".into());
    }
    if q.flagged_only {
        keys.push("FLAGGED".into());
    }
    if let (Some(since), Some(before)) = (q.since, q.before)
        && since >= before
    {
        return Err(BackendError::InvalidInput("'since' must be earlier than 'before'".into()));
    }
    if keys.is_empty() {
        keys.push("ALL".into());
    }
    let mut args = String::new();
    if non_ascii {
        args.push_str("CHARSET UTF-8 ");
    }
    args.push_str(&keys.join(" "));
    Ok(SearchCriteria { command_args: args })
}

/// Normalizes the requested limit.
pub fn effective_limit(limit: u32) -> usize {
    match limit {
        0 => DEFAULT_RESULTS as usize,
        n => n.min(MAX_RESULTS) as usize,
    }
}

/// Compacts sorted UIDs into an IMAP sequence set (`1:3,7`). Input must be non-empty and non-zero.
pub fn uid_set(uids: &[u32]) -> BackendResult<String> {
    let mut v: Vec<u32> = uids.to_vec();
    v.sort_unstable();
    v.dedup();
    if v.is_empty() {
        return Err(BackendError::InvalidInput("no message uid given".into()));
    }
    if v[0] == 0 {
        return Err(BackendError::InvalidInput("message uid 0 is not valid".into()));
    }
    let mut parts: Vec<String> = Vec::new();
    let mut start = v[0];
    let mut prev = v[0];
    for &u in &v[1..] {
        if u == prev + 1 {
            prev = u;
            continue;
        }
        parts.push(if start == prev { start.to_string() } else { format!("{start}:{prev}") });
        start = u;
        prev = u;
    }
    parts.push(if start == prev { start.to_string() } else { format!("{start}:{prev}") });
    Ok(parts.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q() -> MailQuery {
        MailQuery { limit: 10, ..Default::default() }
    }

    #[test]
    fn empty_query_is_all() {
        assert_eq!(build_criteria(&q()).unwrap().command_args, "ALL");
    }

    #[test]
    fn combines_keys_in_order() {
        let mut query = q();
        query.from = Some("alice@example.com".into());
        query.subject = Some("invoice".into());
        query.unseen_only = true;
        query.since = NaiveDate::from_ymd_opt(2026, 2, 1);
        query.before = NaiveDate::from_ymd_opt(2026, 12, 31);
        assert_eq!(
            build_criteria(&query).unwrap().command_args,
            "FROM \"alice@example.com\" SUBJECT \"invoice\" SINCE 1-Feb-2026 BEFORE 31-Dec-2026 UNSEEN"
        );
    }

    #[test]
    fn escapes_quotes_and_backslashes() {
        let mut query = q();
        query.text = Some(r#"say "hi" \ now"#.into());
        assert_eq!(build_criteria(&query).unwrap().command_args, r#"TEXT "say \"hi\" \\ now""#);
    }

    #[test]
    fn injection_attempts_stay_inside_the_quoted_string() {
        let mut query = q();
        query.text = Some("x\" ALL) A1 DELETE INBOX \"".into());
        let args = build_criteria(&query).unwrap().command_args;
        assert_eq!(args, r#"TEXT "x\" ALL) A1 DELETE INBOX \"""#);
    }

    #[test]
    fn rejects_line_breaks_and_control_characters() {
        for bad in ["a\r\nA2 LOGOUT", "a\nb", "a\rb", "a\0b", "a\u{7}b"] {
            let mut query = q();
            query.from = Some(bad.into());
            assert!(matches!(build_criteria(&query), Err(BackendError::InvalidInput(_))), "{bad:?}");
        }
    }

    #[test]
    fn non_ascii_selects_utf8_charset() {
        let mut query = q();
        query.subject = Some("fattura è scaduta".into());
        assert_eq!(build_criteria(&query).unwrap().command_args, "CHARSET UTF-8 SUBJECT \"fattura è scaduta\"");
    }

    #[test]
    fn blank_terms_are_ignored_and_long_terms_rejected() {
        let mut query = q();
        query.from = Some("   ".into());
        assert_eq!(build_criteria(&query).unwrap().command_args, "ALL");
        query.from = Some("a".repeat(300));
        assert!(build_criteria(&query).is_err());
    }

    #[test]
    fn inverted_date_range_is_rejected() {
        let mut query = q();
        query.since = NaiveDate::from_ymd_opt(2026, 5, 1);
        query.before = NaiveDate::from_ymd_opt(2026, 4, 1);
        assert!(build_criteria(&query).is_err());
    }

    #[test]
    fn limits() {
        assert_eq!(effective_limit(0), 50);
        assert_eq!(effective_limit(5), 5);
        assert_eq!(effective_limit(9999), 200);
    }

    #[test]
    fn uid_sets_are_compacted() {
        assert_eq!(uid_set(&[5, 3, 4, 9, 3]).unwrap(), "3:5,9");
        assert_eq!(uid_set(&[7]).unwrap(), "7");
        assert!(uid_set(&[]).is_err());
        assert!(uid_set(&[0, 1]).is_err());
    }
}
