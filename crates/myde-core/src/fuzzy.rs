//! JetBrains-style matching: the query's characters in order, word starts count most.

/// Word start: the first character, one after `_ - . / : + space`, a capital after a small letter.
fn word_starts(c: &[char]) -> Vec<bool> {
    (0..c.len())
        .map(|i| {
            i == 0
                || matches!(c[i - 1], '_' | '-' | '.' | '/' | ':' | '+' | ' ')
                || (c[i - 1].is_lowercase() && c[i].is_uppercase())
        })
        .collect()
}

const NONE: i64 = i64::MIN / 4;

/// Score of `cand` for `query` (higher is better), `None` if the characters do not occur in order.
pub fn score(query: &str, cand: &str) -> Option<i64> {
    // One char each for query and candidate (`İ` lowers to two): both sides alike. `+` counts as a
    // space, so `ctrl d` finds `Ctrl+D`.
    let low = |ch: char| if ch == '+' { ' ' } else { ch.to_lowercase().next().unwrap_or(ch) };
    let q: Vec<char> = query.chars().map(low).collect();
    let c: Vec<char> = cand.chars().collect();
    let lower: Vec<char> = c.iter().map(|&ch| low(ch)).collect();
    if q.is_empty() {
        return Some(0);
    }
    if q.len() > c.len() {
        return None;
    }
    let starts = word_starts(&c);
    // best[i]: best score with the query so far matched and its last character at `i`.
    let mut prev = vec![NONE; c.len()];
    for (k, &qc) in q.iter().enumerate() {
        let mut cur = vec![NONE; c.len()];
        let mut before = NONE; // best of prev[..i-1]: a gap before position i
        for i in 0..c.len() {
            if i >= 2 {
                before = before.max(prev[i - 2]);
            }
            if lower[i] != qc {
                continue;
            }
            let bonus = 1 + if starts[i] { 10 } else { 0 };
            cur[i] = if k == 0 {
                bonus + if i == 0 { 15 } else { 0 }
            } else {
                let run = if i >= 1 && prev[i - 1] > NONE { prev[i - 1] + 5 } else { NONE };
                let best = run.max(before);
                if best == NONE {
                    continue;
                }
                best + bonus
            };
        }
        prev = cur;
    }
    let best = prev.into_iter().max().filter(|&s| s > NONE)?;
    Some(best + if lower == q { 1000 } else { 0 })
}

/// Indices of the keys matching `query`, best first (score, then shorter, then alphabetical).
/// An empty query keeps the input order.
pub fn rank<'a>(query: &str, keys: impl IntoIterator<Item = &'a str>) -> Vec<usize> {
    rank_any(query, keys.into_iter().map(std::iter::once))
}

/// Like `rank` for entries with several keys (a name and its shortcuts): the best key counts.
pub fn rank_any<'a, K: IntoIterator<Item = &'a str>>(query: &str, entries: impl IntoIterator<Item = K>) -> Vec<usize> {
    let query = query.trim();
    let entries = entries.into_iter().enumerate();
    if query.is_empty() {
        return entries.map(|(i, _)| i).collect();
    }
    let order = |a: &(i64, usize, &str, usize), b: &(i64, usize, &str, usize)| {
        b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(b.2)).then(a.3.cmp(&b.3))
    };
    let mut hits: Vec<(i64, usize, &str, usize)> = entries
        .filter_map(|(i, keys)| {
            keys.into_iter().filter_map(|k| Some((score(query, k)?, k.chars().count(), k, i))).min_by(order)
        })
        .collect();
    hits.sort_by(order);
    hits.into_iter().map(|h| h.3).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranked<'a>(q: &str, keys: &[&'a str]) -> Vec<&'a str> {
        rank(q, keys.iter().copied()).into_iter().map(|i| keys[i]).collect()
    }

    #[test]
    fn characters_must_occur_in_order() {
        assert!(score("fmc", "free_my_cache").is_some());
        assert!(score("MAIN", "main.c").is_some(), "case does not matter");
        assert!(score("ä", "Ärger.c").is_some());
        assert_eq!(score("ba", "ab"), None);
        assert_eq!(score("fmc", "format"), None);
        assert_eq!(score("x", ""), None);
        assert!(score("İst", "İstanbul.c").is_some(), "a capital that lowers to two chars");
        assert!(score("ist", "İstanbul.c").is_some());
    }

    #[test]
    fn word_starts_and_camel_humps_win() {
        assert!(score("fima", "FileManager") > score("fima", "profile_map_a"));
        assert!(score("fmc", "free_my_cache") > score("fmc", "afm_c"));
        assert!(score("pr", "print") > score("pr", "sprint"), "prefix bonus");
    }

    #[test]
    fn exact_first_then_shorter_then_alphabetical() {
        assert_eq!(ranked("fmc", &["afm_c", "free_my_cache", "fmc"]), vec!["fmc", "free_my_cache", "afm_c"]);
        assert_eq!(ranked("ab", &["xab", "ab_long", "ab"]), vec!["ab", "ab_long", "xab"]);
        assert_eq!(ranked("a", &["ba", "ca"]), vec!["ba", "ca"], "equal score and length: alphabetical");
    }

    #[test]
    fn empty_query_keeps_order_and_misses_are_dropped() {
        assert_eq!(ranked("", &["z", "a"]), vec!["z", "a"]);
        assert_eq!(ranked("  ", &["z", "a"]), vec!["z", "a"]);
        assert_eq!(ranked("q", &["z", "a"]), Vec::<&str>::new());
    }

    #[test]
    fn plus_and_space_are_alike() {
        assert!(score("ctrl d", "Ctrl+D") > score("ctrl d", "Ctrl+Shift+D"), "exact despite + vs space");
        assert!(score("ctrl+d", "Ctrl D").is_some());
        assert!(score("csa", "Ctrl+Shift+A") > score("csa", "Ctrl+Alt+S"), "+ starts a word");
    }

    #[test]
    fn the_best_key_of_an_entry_counts() {
        let entries = [vec!["Copy", "Ctrl+C", "Ctrl+Insert"], vec!["Paste", "Ctrl+V"]];
        assert_eq!(rank_any("ctrl ins", entries.iter().map(|e| e.iter().copied())), vec![0]);
        assert_eq!(rank_any("paste", entries.iter().map(|e| e.iter().copied())), vec![1]);
        assert_eq!(rank_any("ctrl", entries.iter().map(|e| e.iter().copied())), vec![0, 1], "Ctrl+C before Ctrl+V");
    }
}
