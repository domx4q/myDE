//! Word completion from the text (`Alt+/`, Spec 12.1): words that start with the typed prefix,
//! nearest before the caret first, then after it, then from other texts.

use crate::text::is_word_char;

/// Words of `text` with their start (char index).
pub fn words(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start: Option<(usize, usize)> = None; // (char index, byte index)
    for (ci, (bi, c)) in text.char_indices().enumerate() {
        match (is_word_char(c), start) {
            (true, None) => start = Some((ci, bi)),
            (false, Some((cs, bs))) => {
                out.push((cs, &text[bs..bi]));
                start = None;
            }
            _ => {}
        }
    }
    if let Some((cs, bs)) = start {
        out.push((cs, &text[bs..]));
    }
    out
}

/// Completions of `prefix`, which starts at char `at` of `text`; each once, best first.
pub fn candidates(text: &str, at: usize, prefix: &str, others: &[&str]) -> Vec<String> {
    let fits = |w: &str| w.len() > prefix.len() && w.starts_with(prefix);
    let ws = words(text);
    let before = ws.iter().rev().filter(|w| w.0 < at).map(|w| w.1);
    let after = ws.iter().filter(|w| w.0 > at).map(|w| w.1);
    let rest = others.iter().flat_map(|t| words(t).into_iter().map(|w| w.1));
    let mut out: Vec<String> = Vec::new();
    for w in before.chain(after).chain(rest).filter(|w| fits(w)) {
        if !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_before_then_after_then_others() {
        let text = "alpha alps\nal beta albatross alps";
        assert_eq!(candidates(text, 11, "al", &["album alpha"]), vec!["alps", "alpha", "albatross", "album"]);
        assert!(candidates(text, 11, "zz", &[]).is_empty());
        assert_eq!(
            candidates("Größe größer grö", 13, "grö", &[]),
            vec!["größer"],
            "case matters, umlauts are word chars"
        );
    }
}
