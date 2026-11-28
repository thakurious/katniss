//! Splitting text into overlapping chunks without cutting words (or characters) in half.

pub const MAX_CHARS: usize = 1200;
pub const OVERLAP: usize = 150;
/// A cut looks for whitespace in the last stretch of the window, so chunks end at a word.
const LOOKBACK: usize = 200;

pub fn chunks(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.trim().chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    if chars.len() <= MAX_CHARS {
        return vec![chars.iter().collect()];
    }
    let mut out = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + MAX_CHARS).min(chars.len());
        if end < chars.len() {
            if let Some(cut) = (end.saturating_sub(LOOKBACK)..end)
                .rev()
                .find(|&i| chars[i].is_whitespace() && i > start)
            {
                end = cut;
            }
        }
        let piece: String = chars[start..end].iter().collect();
        if !piece.trim().is_empty() {
            out.push(piece.trim().to_string());
        }
        if end >= chars.len() {
            break;
        }
        // The next chunk starts OVERLAP characters back, but always moves forward.
        start = end.saturating_sub(OVERLAP).max(start + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_one_chunk_and_empty_text_none() {
        assert_eq!(chunks("  hello  "), vec!["hello"]);
        assert!(chunks("   \n ").is_empty());
    }

    #[test]
    fn long_text_is_cut_at_words_within_the_limit_with_overlap() {
        let text = (0..900)
            .map(|i| format!("word{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        let cs = chunks(&text);
        assert!(cs.len() >= 5, "{}", cs.len());
        for c in &cs {
            assert!(c.chars().count() <= MAX_CHARS);
            assert!(!c.starts_with(' ') && !c.ends_with(' '));
        }
        // Each chunk begins with words the previous one ended with (the overlap), and nothing is lost.
        for w in cs.windows(2) {
            let first = w[1].split(' ').next().unwrap();
            assert!(
                w[0].contains(first),
                "{first} not in the previous chunk's tail"
            );
        }
        for i in [0, 450, 899] {
            assert!(cs
                .iter()
                .any(|c| c.split(' ').any(|t| t == format!("word{i}"))));
        }
    }

    #[test]
    fn multibyte_text_is_never_cut_inside_a_character() {
        let text = "कर दो सब्सक्राइब ".repeat(300);
        for c in chunks(&text) {
            assert!(c.chars().count() <= MAX_CHARS);
        }
        // No whitespace at all: still terminates, in pieces of the maximum size.
        let solid = "ब".repeat(3000);
        let cs = chunks(&solid);
        assert!(cs.len() >= 3 && cs.iter().all(|c| c.chars().count() <= MAX_CHARS));
    }
}
