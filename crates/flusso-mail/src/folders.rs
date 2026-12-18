//! Special-use folder detection and folder name resolution.

use flusso_core::backend::{MailFolder, SpecialUse};

/// Localized / provider specific names (lower case, leaf name only).
const NAME_TABLE: &[(SpecialUse, &[&str])] = &[
    (
        SpecialUse::Sent,
        &[
            "sent",
            "sent items",
            "sent messages",
            "sent mail",
            "posta inviata",
            "inviata",
            "inviati",
            "messaggi inviati",
            "elementi inviati",
            "gesendet",
            "gesendete objekte",
            "gesendete elemente",
            "envoyés",
            "envoyes",
            "éléments envoyés",
            "elements envoyes",
            "enviados",
            "elementos enviados",
            "correo enviado",
            "enviadas",
        ],
    ),
    (
        SpecialUse::Drafts,
        &["drafts", "draft", "bozze", "bozza", "entwürfe", "entwurfe", "brouillons", "borradores", "rascunhos"],
    ),
    (
        SpecialUse::Trash,
        &[
            "trash",
            "bin",
            "deleted",
            "deleted items",
            "deleted messages",
            "cestino",
            "posta eliminata",
            "elementi eliminati",
            "eliminati",
            "papierkorb",
            "gelöschte objekte",
            "gelöschte elemente",
            "corbeille",
            "éléments supprimés",
            "papelera",
            "elementos eliminados",
            "lixeira",
        ],
    ),
    (
        SpecialUse::Junk,
        &[
            "junk",
            "junk e-mail",
            "junk email",
            "spam",
            "bulk mail",
            "posta indesiderata",
            "indesiderata",
            "indesiderate",
            "posta indesiderata (spam)",
            "werbung",
            "courrier indésirable",
            "pourriels",
            "correo no deseado",
            "no deseado",
        ],
    ),
    (SpecialUse::Archive, &["archive", "archives", "archivio", "archivi", "archiv", "archivo", "arquivo", "archivage"]),
    (SpecialUse::All, &["all mail", "tutti i messaggi", "alle nachrichten", "tous les messages", "todos los mensajes"]),
    (SpecialUse::Flagged, &["starred", "con stella", "speciali", "markiert"]),
];

/// Whether `parent` (the part of a folder name before its leaf) may hold special folders:
/// the root, `INBOX` (Courier/Cyrus style `INBOX.Sent`) or the Gmail namespaces.
fn is_special_parent(parent: &str) -> bool {
    let p = parent.to_lowercase();
    p.is_empty() || p == "inbox" || p == "[gmail]" || p == "[google mail]" || p == "[googlemail]"
}

/// Splits a name at its last delimiter, trying the declared delimiter and then `/` and `.`.
fn split_leaf<'a>(name: &'a str, delimiter: Option<&str>) -> (&'a str, &'a str) {
    let mut best: Option<usize> = None;
    let mut delims: Vec<char> = delimiter.and_then(|d| d.chars().next()).into_iter().collect();
    for d in ['/', '.'] {
        if !delims.contains(&d) {
            delims.push(d);
        }
    }
    for d in delims {
        if let Some(i) = name.rfind(d) {
            best = Some(best.map_or(i, |b| b.max(i)));
        }
    }
    match best {
        Some(i) => {
            let sep_len = name[i..].chars().next().map_or(1, char::len_utf8);
            (&name[..i], &name[i + sep_len..])
        }
        None => ("", name),
    }
}

/// Detects the special use of a folder from the server attributes first, then from its name.
pub fn detect_special_use(name: &str, delimiter: Option<&str>, attrs: &[SpecialUse]) -> Option<SpecialUse> {
    if let Some(a) = attrs.first() {
        return Some(*a);
    }
    if name.eq_ignore_ascii_case("INBOX") {
        return Some(SpecialUse::Inbox);
    }
    let (parent, leaf) = split_leaf(name, delimiter);
    if !is_special_parent(parent) {
        return None;
    }
    let leaf = leaf.trim().to_lowercase();
    NAME_TABLE.iter().find(|(_, names)| names.contains(&leaf.as_str())).map(|(u, _)| *u)
}

/// Drops the special use of folders that got it only from their name when another folder
/// declares the same use with a server attribute (e.g. `\Trash` on "Cestino" beats a plain
/// folder called "Bin"). Input: `(folder, special use came from a server attribute)`.
pub fn prefer_attribute_special_uses(found: Vec<(MailFolder, bool)>) -> Vec<MailFolder> {
    let declared: Vec<SpecialUse> =
        found.iter().filter(|(_, from_attr)| *from_attr).filter_map(|(f, _)| f.special_use).collect();
    found
        .into_iter()
        .map(|(mut f, from_attr)| {
            if !from_attr && f.special_use.is_some_and(|u| u != SpecialUse::Inbox && declared.contains(&u)) {
                f.special_use = None;
            }
            f
        })
        .collect()
}

/// The folder carrying a given special use (first match; see [`prefer_attribute_special_uses`]
/// for why server attributes win).
pub fn find_special(folders: &[MailFolder], usage: SpecialUse) -> Option<&MailFolder> {
    folders.iter().find(|f| f.special_use == Some(usage))
}

fn alias_use(requested: &str) -> Option<SpecialUse> {
    match requested.trim().to_lowercase().as_str() {
        "inbox" => Some(SpecialUse::Inbox),
        "sent" | "sent items" | "sent mail" | "inviata" | "posta inviata" => Some(SpecialUse::Sent),
        "drafts" | "draft" | "bozze" => Some(SpecialUse::Drafts),
        "trash" | "bin" | "cestino" | "deleted items" => Some(SpecialUse::Trash),
        "junk" | "spam" => Some(SpecialUse::Junk),
        "archive" | "archivio" => Some(SpecialUse::Archive),
        _ => None,
    }
}

/// Resolves a requested folder name against the server folders: exact match, then
/// case-insensitive match, then well-known aliases (`Sent`, `Trash`, ...).
pub fn resolve_folder<'a>(folders: &'a [MailFolder], requested: &str) -> Option<&'a MailFolder> {
    let requested = requested.trim();
    folders
        .iter()
        .find(|f| f.name == requested)
        .or_else(|| folders.iter().find(|f| f.name.eq_ignore_ascii_case(requested)))
        .or_else(|| alias_use(requested).and_then(|u| find_special(folders, u)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str, su: Option<SpecialUse>) -> MailFolder {
        MailFolder { name: name.into(), delimiter: Some("/".into()), special_use: su, total: None, unseen: None }
    }

    #[test]
    fn attributes_win_over_names() {
        assert_eq!(detect_special_use("Custom", Some("/"), &[SpecialUse::Sent]), Some(SpecialUse::Sent));
    }

    #[test]
    fn detects_inbox_and_english_names() {
        assert_eq!(detect_special_use("inbox", Some("/"), &[]), Some(SpecialUse::Inbox));
        assert_eq!(detect_special_use("Sent Items", Some("/"), &[]), Some(SpecialUse::Sent));
        assert_eq!(detect_special_use("Drafts", None, &[]), Some(SpecialUse::Drafts));
        assert_eq!(detect_special_use("Deleted Items", None, &[]), Some(SpecialUse::Trash));
        assert_eq!(detect_special_use("Junk E-mail", None, &[]), Some(SpecialUse::Junk));
    }

    #[test]
    fn detects_italian_names() {
        assert_eq!(detect_special_use("Posta inviata", Some("/"), &[]), Some(SpecialUse::Sent));
        assert_eq!(detect_special_use("Bozze", Some("/"), &[]), Some(SpecialUse::Drafts));
        assert_eq!(detect_special_use("Cestino", Some("/"), &[]), Some(SpecialUse::Trash));
        assert_eq!(detect_special_use("Posta indesiderata", Some("/"), &[]), Some(SpecialUse::Junk));
        assert_eq!(detect_special_use("Archivio", Some("/"), &[]), Some(SpecialUse::Archive));
    }

    #[test]
    fn detects_gmail_folders() {
        assert_eq!(detect_special_use("[Gmail]/Sent Mail", Some("/"), &[]), Some(SpecialUse::Sent));
        assert_eq!(detect_special_use("[Gmail]/Drafts", Some("/"), &[]), Some(SpecialUse::Drafts));
        assert_eq!(detect_special_use("[Gmail]/Trash", Some("/"), &[]), Some(SpecialUse::Trash));
        assert_eq!(detect_special_use("[Gmail]/Spam", Some("/"), &[]), Some(SpecialUse::Junk));
        assert_eq!(detect_special_use("[Gmail]/All Mail", Some("/"), &[]), Some(SpecialUse::All));
        assert_eq!(detect_special_use("[Gmail]/Starred", Some("/"), &[]), Some(SpecialUse::Flagged));
        assert_eq!(detect_special_use("[Google Mail]/Bin", Some("/"), &[]), Some(SpecialUse::Trash));
    }

    #[test]
    fn detects_dotted_inbox_namespace() {
        assert_eq!(detect_special_use("INBOX.Sent", Some("."), &[]), Some(SpecialUse::Sent));
        assert_eq!(detect_special_use("INBOX.Posta inviata", Some("."), &[]), Some(SpecialUse::Sent));
    }

    #[test]
    fn ignores_nested_lookalikes() {
        assert_eq!(detect_special_use("Clients/Acme/Sent", Some("/"), &[]), None);
        assert_eq!(detect_special_use("Projects", Some("/"), &[]), None);
    }

    #[test]
    fn server_attributes_beat_name_lookalikes() {
        let found = vec![
            (folder("Bin", Some(SpecialUse::Trash)), false),
            (folder("Cestino", Some(SpecialUse::Trash)), true),
            (folder("Drafts", Some(SpecialUse::Drafts)), false),
        ];
        let out = prefer_attribute_special_uses(found);
        assert_eq!(find_special(&out, SpecialUse::Trash).unwrap().name, "Cestino");
        assert_eq!(out[0].special_use, None, "the look-alike loses its special use");
        // no attribute for Drafts: the name-based guess stays
        assert_eq!(find_special(&out, SpecialUse::Drafts).unwrap().name, "Drafts");
    }

    #[test]
    fn resolves_names_and_aliases() {
        let folders = vec![
            folder("INBOX", Some(SpecialUse::Inbox)),
            folder("Posta inviata", Some(SpecialUse::Sent)),
            folder("Cestino", Some(SpecialUse::Trash)),
            folder("Work", None),
        ];
        assert_eq!(resolve_folder(&folders, "Work").unwrap().name, "Work");
        assert_eq!(resolve_folder(&folders, "work").unwrap().name, "Work");
        assert_eq!(resolve_folder(&folders, "Sent").unwrap().name, "Posta inviata");
        assert_eq!(resolve_folder(&folders, "trash").unwrap().name, "Cestino");
        assert!(resolve_folder(&folders, "Nope").is_none());
    }
}
