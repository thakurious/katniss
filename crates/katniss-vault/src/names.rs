//! File names for notes: Obsidian-safe, short, and stable once created (a renamed note is found again by
//! its `katniss_id`, so a name is only ever computed for a note that doesn't exist yet).

const FORBIDDEN: &[char] = &[
    '/', '\\', ':', '*', '?', '"', '<', '>', '|', '#', '^', '[', ']',
];
const MAX: usize = 120;

/// A file-name stem: forbidden characters removed, whitespace collapsed, no leading dot, ≤ 120 chars
/// (cut on a character boundary), never empty.
pub fn sanitize(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !FORBIDDEN.contains(c) && !c.is_control())
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches(|c: char| c == '.' || c == ' ');
    let cut: String = trimmed.chars().take(MAX).collect();
    let cut = cut.trim_end().to_string();
    if cut.is_empty() {
        "untitled".into()
    } else {
        cut
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_characters_go_and_length_is_capped_on_a_char_boundary() {
        assert_eq!(sanitize("fix: a/b \"c\" #12 [x]"), "fix ab c 12 x");
        assert_eq!(sanitize("  ..hidden.. "), "hidden");
        assert_eq!(sanitize("///"), "untitled");
        let long = "é".repeat(300);
        assert_eq!(sanitize(&long).chars().count(), 120);
        assert_eq!(sanitize("a\n\tb"), "a b");
    }
}
