/// Whether `c` may reach a terminal from imported text: no control
/// character, and none of the bidirectional formatting characters (U+061C,
/// U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069), which reorder what is
/// shown without being control characters to `char`.
pub fn shown(c: char) -> bool {
    !c.is_control()
        && !matches!(
            c,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        )
}

/// `text` with only what [`shown`] lets through. This lossy projection is
/// retained for older display contracts; evidence-bearing text uses [`escape`].
pub fn for_terminal(text: &str) -> String {
    text.chars().filter(|c| shown(*c)).collect()
}

/// `text` as visible terminal text without silently dropping or joining any
/// of it. Ordinary Unicode is unchanged. Backslashes and characters that a
/// terminal could interpret are escaped, so a literal `\\n` remains distinct
/// from a line feed, and no control or bidirectional character reaches the
/// terminal raw. Unicode line and paragraph separators are escaped as well.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if !shown(c) || matches!(c, '\u{2028}' | '\u{2029}') => {
                out.extend(c.escape_unicode());
            }
            c => out.push(c),
        }
    }
    out
}

/// `n` with its noun, singular for one: "1 session", "2 sessions".
pub fn many(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else if noun == "session family" {
        format!("{n} session families")
    } else {
        format!("{n} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::{escape, many};

    #[test]
    fn session_family_has_an_irregular_plural() {
        assert_eq!(many(1, "session family"), "1 session family");
        assert_eq!(many(2, "session family"), "2 session families");
    }

    #[test]
    fn terminal_escaping_is_visible_and_preserves_legitimate_text() {
        assert_eq!(escape("plain δ🙂"), "plain δ🙂");
        assert_eq!(
            escape("/work/legit\nmultiline\tcwd-δ🙂\\raw\u{202e}\u{1b}\u{2028}"),
            "/work/legit\\nmultiline\\tcwd-δ🙂\\\\raw\\u{202e}\\u{1b}\\u{2028}"
        );
    }
}
