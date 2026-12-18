//! Short human descriptions (Italian, for the activity log and the queue) built only from safe
//! argument fields: bodies, file contents and anything secret never end up here.

use flusso_core::models::{Action, DecidedBy};
use serde_json::Value;

use crate::catalog::names::*;

/// Max characters of an activity / queue summary.
pub const SUMMARY_MAX_CHARS: usize = 200;

/// Cuts `s` to at most `max` characters, adding `…` when cut. Line breaks become spaces.
pub fn truncate(s: &str, max: usize) -> String {
    let flat: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let flat = flat.trim();
    if flat.chars().count() <= max {
        return flat.to_owned();
    }
    let mut out: String = flat.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Cuts a long text (bodies, errors) keeping line breaks.
pub fn truncate_text(s: &str, max: usize) -> (String, bool) {
    if s.chars().count() <= max {
        return (s.to_owned(), false);
    }
    let mut out: String = s.chars().take(max).collect();
    out.push_str("\n…");
    (out, true)
}

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn short(args: &Value, key: &str, max: usize) -> String {
    arg(args, key).map(|s| truncate(s, max)).unwrap_or_else(|| "?".into())
}

fn folder_and_path(args: &Value, path_key: &str) -> String {
    let folder = short(args, "folder", 40);
    match arg(args, path_key) {
        Some(p) => format!("{folder}/{}", truncate(p, 100)),
        None => folder,
    }
}

/// One line describing a read call (or a refused call of any tool).
pub fn call_summary(tool: &str, args: &Value) -> String {
    let s = match tool {
        MAIL_LIST_ACCOUNTS => "Elenco account email".to_owned(),
        MAIL_LIST_FOLDERS => format!("Cartelle email di {}", short(args, "account", 60)),
        MAIL_SEARCH => {
            let mut s = format!(
                "Ricerca email in {} / {}",
                short(args, "account", 40),
                arg(args, "folder").map(|f| truncate(f, 40)).unwrap_or_else(|| "INBOX".into())
            );
            if let Some(t) = arg(args, "text").or_else(|| arg(args, "subject")).or_else(|| arg(args, "from")) {
                s.push_str(&format!(" «{}»", truncate(t, 40)));
            }
            s
        }
        MAIL_READ => format!(
            "Lettura email {} in {} / {}",
            args.get("uid").map(|u| u.to_string()).unwrap_or_else(|| "?".into()),
            short(args, "account", 40),
            arg(args, "folder").map(|f| truncate(f, 40)).unwrap_or_else(|| "INBOX".into())
        ),
        MAIL_SEND => format!("Invio email «{}» da {}", short(args, "subject", 60), short(args, "account", 40)),
        MAIL_REPLY => format!(
            "Risposta all'email {} da {}",
            args.get("uid").map(|u| u.to_string()).unwrap_or_default(),
            short(args, "account", 40)
        ),
        MAIL_SAVE_DRAFT => format!("Bozza «{}» in {}", short(args, "subject", 60), short(args, "account", 40)),
        MAIL_MOVE => {
            format!("Spostamento email in {} verso {}", short(args, "account", 40), short(args, "destination", 40))
        }
        MAIL_SET_FLAGS => format!("Cambio stato email in {}", short(args, "account", 40)),
        MAIL_DELETE => format!("Eliminazione email in {}", short(args, "account", 40)),
        FILES_LIST_ROOTS => "Elenco cartelle".to_owned(),
        FILES_LIST => format!("Elenco {}", folder_and_path(args, "path")),
        FILES_READ => format!("Lettura file {}", folder_and_path(args, "path")),
        FILES_SEARCH => format!("Ricerca «{}» in {}", short(args, "query", 40), short(args, "folder", 40)),
        FILES_WRITE => format!("Scrittura file {}", folder_and_path(args, "path")),
        FILES_MKDIR => format!("Creazione cartella {}", folder_and_path(args, "path")),
        FILES_MOVE => format!("Spostamento {} → {}", folder_and_path(args, "from"), short(args, "to", 100)),
        FILES_DELETE => format!("Eliminazione {}", folder_and_path(args, "path")),
        TELEGRAM_LIST_CHATS => "Elenco chat Telegram".to_owned(),
        TELEGRAM_READ_MESSAGES => format!("Lettura messaggi Telegram di {}", short(args, "chat", 60)),
        // Never the text: summaries end up in the activity log.
        TELEGRAM_SEND_MESSAGE => format!("Invio messaggio Telegram a {}", short(args, "chat", 60)),
        FLUSSO_GUIDELINES => "Lettura linee guida".to_owned(),
        FLUSSO_ACTION_STATUS => format!("Stato dell'azione {}", short(args, "action_id", 40)),
        FLUSSO_PENDING_ACTIONS => "Elenco azioni in attesa".to_owned(),
        FLUSSO_CANCEL_ACTION => format!("Annullamento dell'azione {}", short(args, "action_id", 40)),
        other => format!("Chiamata {}", truncate(other, 60)),
    };
    truncate(&s, SUMMARY_MAX_CHARS)
}

/// Italian label of who decided.
pub fn decided_by_label(d: &DecidedBy) -> &'static str {
    match d {
        DecidedBy::User => "utente",
        DecidedBy::Auto => "auto-approvazione",
        DecidedBy::Rule(_) => "regola automatica",
        DecidedBy::Key => "chiave con auto-approvazione",
        DecidedBy::System => "sistema",
        DecidedBy::Telegram(_) => "Telegram",
    }
}

/// Who approved an action, for the activity log: «Mario via Telegram», «utente», ...
pub fn approver_label(action: &Action) -> String {
    match (&action.decided_by, action.decided_by_name.as_deref()) {
        (Some(DecidedBy::Telegram(_)), Some(name)) => format!("{} via Telegram", truncate(name, 64)),
        (Some(d), _) => decided_by_label(d).to_owned(),
        (None, _) => "utente".to_owned(),
    }
}

/// "1 email" / "3 email" (invariable in Italian) with the right article form.
pub fn count_label(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// Human size (`1,2 MB`).
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", UNITS[unit]).replace('.', ",") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn truncation_and_summaries() {
        assert_eq!(truncate("abc", 5), "abc");
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("a\nb", 10), "a b");
        let s = call_summary(FILES_WRITE, &json!({"folder": "Docs", "path": "a.txt", "content": "TOP SECRET"}));
        assert_eq!(s, "Scrittura file Docs/a.txt");
        let s = call_summary(MAIL_SEND, &json!({"account": "Lavoro", "subject": "Ciao", "body": "secret body"}));
        assert!(!s.contains("secret"));
        let s = call_summary(TELEGRAM_SEND_MESSAGE, &json!({"chat": "Famiglia", "text": "secret text"}));
        assert_eq!(s, "Invio messaggio Telegram a Famiglia");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1,5 KB");
        assert_eq!(truncate_text("abcdef", 3), ("abc\n…".to_owned(), true));
    }
}
