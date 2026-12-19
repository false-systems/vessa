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

/// `text` with only what [`shown`] lets through.
pub fn for_terminal(text: &str) -> String {
    text.chars().filter(|c| shown(*c)).collect()
}

/// `n` with its noun, singular for one: "1 session", "2 sessions".
pub fn many(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}
