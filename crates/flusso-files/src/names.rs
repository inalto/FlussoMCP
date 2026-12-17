//! Helpers shared by every provider: name matching for searches, entry ordering, MIME guess,
//! result caps and search snippets.

use flusso_core::backend::{FileEntry, FileKind};
use flusso_core::{BackendError, BackendResult};

/// Results returned by a search when the caller passes `max_results = 0`.
pub const DEFAULT_SEARCH_RESULTS: usize = 50;
/// Hard upper bound on search results, whatever the caller asks.
pub const MAX_SEARCH_RESULTS: usize = 500;
/// Longest snippet returned for a content match, in characters.
pub const SNIPPET_CHARS: usize = 200;

/// Effective result cap for a search request.
pub fn result_cap(requested: u32) -> usize {
    match requested as usize {
        0 => DEFAULT_SEARCH_RESULTS,
        n => n.min(MAX_SEARCH_RESULTS),
    }
}

/// Case-insensitive name matcher. A query containing `*` or `?` is a glob matched against the
/// whole name (`*.pdf`, `report-202?.docx`); any other query is a substring.
#[derive(Debug, Clone)]
pub struct NameMatcher {
    pattern: Vec<char>,
    lowered: String,
    glob: bool,
}

impl NameMatcher {
    pub fn new(query: &str) -> BackendResult<Self> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(BackendError::InvalidInput("the search query is empty".into()));
        }
        if trimmed.chars().any(|c| c.is_control()) {
            return Err(BackendError::InvalidInput("the search query contains control characters".into()));
        }
        let lowered = trimmed.to_lowercase();
        let glob = lowered.contains(['*', '?']);
        if glob && lowered.chars().all(|c| c == '*' || c == '?') {
            return Err(BackendError::InvalidInput(
                "the search pattern must contain at least one literal character".into(),
            ));
        }
        Ok(Self { pattern: lowered.chars().collect(), lowered, glob })
    }

    /// Whether the query is a glob pattern.
    pub fn is_glob(&self) -> bool {
        self.glob
    }

    /// The lowercased query (for substring searches inside contents).
    pub fn text(&self) -> &str {
        &self.lowered
    }

    /// Longest run of literal characters, used to pre-filter on servers that only support
    /// "name contains" (Google Drive).
    pub fn literal_hint(&self) -> &str {
        if !self.glob {
            return &self.lowered;
        }
        self.lowered.split(['*', '?']).max_by_key(|s| s.chars().count()).unwrap_or("")
    }

    pub fn matches(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        if self.glob {
            let chars: Vec<char> = name.chars().collect();
            glob_match(&self.pattern, &chars)
        } else {
            name.contains(&self.lowered)
        }
    }
}

/// Iterative glob matcher (`*` = any run, `?` = one character) with single-star backtracking:
/// linear in practice, no recursion.
fn glob_match(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_text = 0usize;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            star_text = t;
            p += 1;
        } else if let Some(s) = star {
            p = s + 1;
            star_text += 1;
            t = star_text;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// Directories first, then by name (case-insensitive, then exact for stability).
pub fn sort_entries(entries: &mut [FileEntry]) {
    entries.sort_by(|a, b| {
        let ka = (a.kind != FileKind::Dir, a.name.to_lowercase());
        let kb = (b.kind != FileKind::Dir, b.name.to_lowercase());
        ka.cmp(&kb).then_with(|| a.name.cmp(&b.name)).then_with(|| a.path.cmp(&b.path))
    });
}

/// MIME type guessed from the file extension.
pub fn guess_mime(name: &str) -> Option<String> {
    mime_guess::from_path(name).first_raw().map(str::to_owned)
}

/// Finds the first line containing `needle_lower` (already lowercased). Returns the 1-based
/// line number and a trimmed snippet of at most [`SNIPPET_CHARS`] characters around the match.
pub fn find_line(text: &str, needle_lower: &str) -> Option<(u32, String)> {
    for (idx, line) in text.lines().enumerate() {
        let lowered = line.to_lowercase();
        if let Some(pos) = lowered.find(needle_lower) {
            // `pos` is a byte offset in the lowercased line; convert via char count so the
            // snippet window is computed on the original line safely.
            let char_pos = lowered[..pos].chars().count();
            let line_no = u32::try_from(idx + 1).unwrap_or(u32::MAX);
            return Some((line_no, snippet_around(line, char_pos)));
        }
    }
    None
}

fn snippet_around(line: &str, char_pos: usize) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= SNIPPET_CHARS {
        return line.trim().to_owned();
    }
    let start = char_pos.saturating_sub(SNIPPET_CHARS / 3);
    let end = (start + SNIPPET_CHARS).min(chars.len());
    let start = end.saturating_sub(SNIPPET_CHARS);
    let mut out: String = chars[start..end].iter().collect();
    if start > 0 {
        out.insert(0, '…');
    }
    if end < chars.len() {
        out.push('…');
    }
    out.trim().to_owned()
}

/// Rejects names that cannot be addressed by a `/`-separated relative path (remote providers
/// may store such names; they are skipped in listings).
pub fn is_addressable_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\'])
        && !name.chars().any(char::is_control)
}

/// Human readable byte size in Italian notation (for connection reports).
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]).replace('.', ",") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: FileKind) -> FileEntry {
        FileEntry { path: name.into(), name: name.into(), kind, size: None, modified: None, mime: None }
    }

    #[test]
    fn substring_and_glob() {
        let m = NameMatcher::new("Report").unwrap();
        assert!(!m.is_glob());
        assert!(m.matches("annual-REPORT-2026.pdf"));
        assert!(!m.matches("notes.txt"));

        let g = NameMatcher::new("*.PDF").unwrap();
        assert!(g.is_glob());
        assert!(g.matches("a.pdf"));
        assert!(g.matches(".pdf"));
        assert!(!g.matches("a.pdf.bak"));
        let q = NameMatcher::new("report-202?.*").unwrap();
        assert!(q.matches("Report-2026.docx"));
        assert!(!q.matches("report-20261.docx"));
        assert_eq!(q.literal_hint(), "report-202");
        let multi = NameMatcher::new("a*b*c").unwrap();
        assert!(multi.matches("axxbyyc"));
        assert!(multi.matches("abc"));
        assert!(!multi.matches("axxbyy"));
        assert!(NameMatcher::new("  ").is_err());
        assert!(NameMatcher::new("**").is_err());
        assert!(NameMatcher::new("a\u{1}").is_err());
    }

    #[test]
    fn ordering_dirs_first() {
        let mut v = vec![
            entry("b.txt", FileKind::File),
            entry("Zeta", FileKind::Dir),
            entry("A.txt", FileKind::File),
            entry("alpha", FileKind::Dir),
        ];
        sort_entries(&mut v);
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["alpha", "Zeta", "A.txt", "b.txt"]);
    }

    #[test]
    fn caps_and_snippets() {
        assert_eq!(result_cap(0), DEFAULT_SEARCH_RESULTS);
        assert_eq!(result_cap(10), 10);
        assert_eq!(result_cap(1_000_000), MAX_SEARCH_RESULTS);
        let text = "first\nsecond line with Needle inside\nthird";
        assert_eq!(find_line(text, "needle"), Some((2, "second line with Needle inside".into())));
        let long = format!("{}needle{}", "x".repeat(500), "y".repeat(500));
        let (_, snip) = find_line(&long, "needle").unwrap();
        assert!(snip.contains("needle"));
        assert!(snip.chars().count() <= SNIPPET_CHARS + 2);
        assert!(find_line("nothing", "needle").is_none());
    }

    #[test]
    fn misc_helpers() {
        assert_eq!(guess_mime("a.pdf").as_deref(), Some("application/pdf"));
        assert!(guess_mime("noext").is_none());
        assert!(is_addressable_name("ok.txt"));
        assert!(!is_addressable_name("a/b"));
        assert!(!is_addressable_name(".."));
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1,5 KB");
    }
}
