//! Text helpers: HTML sanitizing and conversion, truncation, quoting.

use std::collections::HashSet;

/// Sanitizes untrusted email HTML: scripts, styles, event handlers, forms, remote images and
/// every URL scheme except http(s)/mailto are removed.
pub fn sanitize_html(html: &str) -> String {
    let schemes: HashSet<&str> = ["http", "https", "mailto"].into_iter().collect();
    ammonia::Builder::default()
        .rm_tags(&["img", "form", "input", "button", "iframe", "object", "embed", "video", "audio", "svg"])
        .url_schemes(schemes)
        .clean(html)
        .to_string()
}

/// Converts HTML (sanitized first) to readable plain text; links become numbered footnotes.
pub fn html_to_text(html: &str) -> String {
    let clean = sanitize_html(html);
    let rendered = html2text::config::plain_no_decorate()
        .link_footnotes(true)
        .no_table_borders()
        .string_from_read(clean.as_bytes(), 100)
        .unwrap_or_else(|_| {
            // Extremely malformed input: fall back to a crude tag strip.
            strip_tags(&clean)
        });
    tidy_text(&rendered)
}

fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Normalizes line endings, trims trailing blanks and collapses runs of blank lines.
pub fn tidy_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0;
    for line in text.replace("\r\n", "\n").replace('\r', "\n").lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank_run += 1;
            if blank_run > 1 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

/// Truncates to at most `max` characters; returns whether something was cut.
pub fn truncate_chars(text: &str, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        Some((idx, _)) => (text[..idx].to_string(), true),
        None => (text.to_string(), false),
    }
}

/// One-line preview of a body.
pub fn snippet(text: &str, max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_chars(&flat, max).0
}

/// Escapes text for inclusion in HTML.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Escapes text and turns line breaks into `<br>`.
pub fn text_to_html(text: &str) -> String {
    escape_html(text).replace("\r\n", "\n").replace('\n', "<br>\n")
}

/// Prefixes every line with `> ` (nesting existing quotes as `> >`).
pub fn quote_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .lines()
        .map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_to_text_is_readable() {
        let html = "<html><head><style>p{color:red}</style></head><body><h1>Hello</h1><p>First <b>bold</b> line</p>\
                    <ul><li>one</li><li>two</li></ul><p>See <a href=\"https://example.com/x\">the site</a></p></body></html>";
        let text = html_to_text(html);
        assert!(text.contains("Hello"), "{text}");
        assert!(text.contains("First bold line"), "{text}");
        assert!(text.contains("one") && text.contains("two"), "{text}");
        assert!(text.contains("the site"), "{text}");
        assert!(text.contains("https://example.com/x"), "{text}");
        assert!(!text.contains("color:red"), "{text}");
        assert!(!text.contains('<'), "{text}");
    }

    #[test]
    fn scripts_and_remote_content_are_removed() {
        let html = "<p onclick=\"evil()\">hi</p><script>alert(1)</script><img src=\"http://track.example/p.gif\">\
                    <a href=\"javascript:alert(2)\">x</a><iframe src=\"http://e\"></iframe><form action=\"/p\"><input name=a></form>";
        let clean = sanitize_html(html);
        assert!(clean.contains("hi"));
        for bad in ["script", "onclick", "track.example", "javascript:", "iframe", "<form", "<input", "alert"] {
            assert!(!clean.contains(bad), "{bad} survived in {clean}");
        }
    }

    #[test]
    fn html_to_text_drops_script_content() {
        let text = html_to_text("<p>visible</p><script>secret()</script>");
        assert!(text.contains("visible"));
        assert!(!text.contains("secret"));
    }

    #[test]
    fn truncation_is_char_safe() {
        assert_eq!(truncate_chars("héllo", 2), ("hé".to_string(), true));
        assert_eq!(truncate_chars("abc", 3), ("abc".to_string(), false));
    }

    #[test]
    fn quoting_and_escaping() {
        assert_eq!(quote_text("a\n\n> b"), "> a\n>\n> > b");
        assert_eq!(escape_html("<a href=\"x\">&"), "&lt;a href=&quot;x&quot;&gt;&amp;");
        assert_eq!(text_to_html("a\nb"), "a<br>\nb");
    }

    #[test]
    fn tidy_collapses_blank_runs() {
        assert_eq!(tidy_text("a  \n\n\n\nb\r\n"), "a\n\nb");
    }
}
