//! Untrusted input never panics: lexers of every language, Markdown, diffs, compiler output,
//! git output, templates, Vim commands, LSP positions, packed notes, crash journals and files of
//! any bytes. Where a parser has an inverse, the round trip holds.

use myde_core::lexer::{LexState, StrEnd, lex_line};
use myde_core::{Lang, Rope, diff, fileio, git, journal, lang, locations, markdown, notes_pack, shellwords, template};
use myde_core::{brackets, clock, decl, folds, fuzzy, hippie, search, symbols, textpos, todo, vim};
use proptest::prelude::*;

/// Text with what trips up parsers: brackets, quotes, comment and escape characters, line breaks
/// of all kinds, tabs, wide and combining chars, emoji and control characters.
fn tricky() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        4 => "[a-z0-9_ ]{0,6}",
        1 => Just("\n".to_string()),
        1 => Just("\r\n".to_string()),
        1 => Just("\r".to_string()),
        1 => Just("\t".to_string()),
        1 => prop::sample::select(vec![
            "/*", "*/", "//", "#", "\"", "'", "`", "\"\"\"", "'''", "\\", "r#\"", "\"#", "{", "}", "(", ")", "[",
            "]", "<", ">", ";", ":", "$", "${", "-->", "<!--", "```", "~~~", "*", "_", "**", "|", "-", "+", "=",
            "#include", "#define", "int ", "if ", "fn ", "def ", "struct ", "TODO", "FIXME", "日本", "👍🏽",
            "e\u{301}", "\u{200d}", "\u{feff}", "\u{0}", "\u{1b}[31m", "\u{7f}", "ä",
        ]).prop_map(str::to_string),
    ];
    prop::collection::vec(piece, 0..40).prop_map(|v| v.concat())
}

fn states() -> Vec<LexState> {
    vec![
        LexState::Normal,
        LexState::BlockComment,
        LexState::LineComment,
        LexState::Preproc,
        LexState::Str(StrEnd::Double),
        LexState::Str(StrEnd::Triple('"')),
        LexState::Str(StrEnd::Triple('\'')),
        LexState::Str(StrEnd::Backtick),
        LexState::Str(StrEnd::Raw(0)),
        LexState::Str(StrEnd::Raw(3)),
        LexState::Str(StrEnd::Template),
        LexState::Str(StrEnd::Single),
        LexState::Str(StrEnd::Escaped),
        LexState::Str(StrEnd::Heredoc { word: 0, tabs: true }),
        LexState::Fence,
    ]
}

/// `n` cases, or PROPTEST_CASES for a longer run.
fn cases(n: u32) -> u32 {
    std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(n)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(128), ..ProptestConfig::default() })]

    /// Every language and start state: spans lie in the line, in order, without overlap.
    #[test]
    fn lexers_keep_spans_in_the_line(line in tricky()) {
        let line = line.replace(['\n', '\r'], " ");
        let len = line.chars().count();
        for l in lang::all() {
            for st in states() {
                let (spans, _) = lex_line(l, &line, st);
                let mut last = 0;
                for s in &spans {
                    prop_assert!(s.start <= s.end && s.end <= len, "{}: {s:?} in {len} chars of {line:?}", l.id);
                    prop_assert!(s.start >= last, "{}: overlap at {s:?} in {line:?}", l.id);
                    last = s.end;
                }
            }
        }
    }

    /// Whole texts in every language: the scanners built on the lexer do not panic either.
    #[test]
    fn scanners_take_any_text(text in tricky()) {
        let rope = Rope::from_str(&text);
        for l in lang::all() {
            let mut hl = myde_core::lexer::Highlighter::new(l);
            for line in (0..rope.len_lines()).rev() {
                let _ = hl.line_spans(&rope, line);
            }
            let br = brackets::scan(&rope, l);
            prop_assert!(br.iter().all(|&(p, _)| p < rope.len_chars().max(1)));
            for f in folds::regions(&rope, l, &br) {
                let _ = folds::placeholder(&rope, &f);
                let _ = folds::hidden_range(&rope, &f);
            }
            let _ = symbols::scan_lang(l, &text);
            let _ = todo::find(&text, l);
            let _ = decl::structure(&rope, l);
            let _ = decl::word_hits(&text, l, "x");
            for pos in [0, rope.len_chars() / 2, rope.len_chars()] {
                let _ = decl::decl_extent(&rope, l, pos);
                let _ = decl::function_body(&rope, l, pos);
                let _ = decl::initializer(&rope, l, pos, rope.len_chars());
            }
        }
    }

    #[test]
    fn markdown_renders_any_text_at_any_width(src in tricky(), width in 0usize..120, a in 0usize..60, b in 0usize..60) {
        let r = markdown::render(&src, width);
        prop_assert!(r.headings.iter().all(|h| h.2 < r.lines.len().max(1)), "{:?}", r.headings);
        let _ = r.texts();
        let _ = r.copy(a, b);
        let _ = r.copy(0, usize::MAX);
    }

    /// The diff gives back both texts, and rolling back every hunk restores the old text (both
    /// sides LF-only, as the editor holds them: lines differing only in their line break count as
    /// equal).
    #[test]
    fn diff_round_trips(old in tricky(), new in tricky()) {
        let lf = |mut s: String| {
            while s.contains("\r\n") {
                s = s.replace("\r\n", "\n");
            }
            s
        };
        let (old, new) = (lf(old), lf(new));
        let lines = diff::diff_lines(&old, &new);
        // Lines as `str::lines` cuts them.
        let side = |keep: diff::Tag| -> Vec<&str> {
            lines.iter().filter(|l| l.tag == diff::Tag::Equal || l.tag == keep).map(|l| l.text.as_str()).collect()
        };
        prop_assert_eq!(side(diff::Tag::Delete), old.lines().collect::<Vec<_>>());
        prop_assert_eq!(side(diff::Tag::Insert), new.lines().collect::<Vec<_>>());
        let hunks = diff::hunks(&old, &new);
        let _ = diff::gutter_marks(&hunks);
        let mut text = Rope::from_str(&new);
        for h in hunks.iter().rev() {
            let (from, to, put) = diff::rollback(&old, &new, h);
            prop_assert!(from <= to && to <= text.len_chars());
            text.remove(from..to);
            text.insert(from, &put);
        }
        // A line break missing only at the very end is no hunk (the last lines count as equal).
        let text = text.to_string();
        prop_assert_eq!(text.strip_suffix('\n').unwrap_or(&text), old.strip_suffix('\n').unwrap_or(&old));
    }

    #[test]
    fn compiler_output_places_lie_in_the_line(line in tricky(), n in 0u64..u64::MAX) {
        for l in [
            line.clone(),
            format!("{line}a.c:{n}:{n}: error: {line}"),
            format!("{line} File \"{line}\", line {n}"),
            format!("x.c:{n}: undefined reference to `{line}'"),
        ] {
            if let Some(p) = locations::find(&l) {
                prop_assert!(p.start <= p.end && p.end <= l.chars().count() && p.line >= 1 && p.col >= 1, "{p:?}");
            }
            let _ = locations::undefined_reference(&l);
        }
        let _ = locations::count(&[line]);
    }

    #[test]
    fn git_output_of_any_bytes(bytes in prop::collection::vec(any::<u8>(), 0..300), text in tricky()) {
        let _ = git::parse_status(&bytes);
        let _ = git::risky_config(&bytes);
        let b = git::parse_blame(&text);
        for c in &b.commits {
            let _ = c.label();
        }
        let blame = format!("{} 1 1 1\nauthor {text}\nauthor-time {text}\nauthor-tz {text}\n\tx\n", "a".repeat(40));
        for c in git::parse_blame(&blame).commits {
            let _ = c.label();
        }
    }

    /// Dates of any commit time and zone (a crafted repository can claim any).
    #[test]
    fn blame_dates_of_any_time(time in any::<i64>(), tz in any::<i32>()) {
        let d = git::date(time, tz);
        prop_assert!(!d.is_empty());
    }

    #[test]
    fn templates_parse_and_fields_lie_in_the_text(body in tricky(), indent in "[ \t]{0,4}") {
        if let Ok(p) = template::parse(&body) {
            let len = p.text.chars().count();
            for occ in &p.fields {
                prop_assert!(occ.iter().all(|&(a, b)| a <= b && b <= len), "{p:?}");
            }
            prop_assert!(p.end.is_none_or(|e| e <= len));
            // After `step` returned false the session is over and dropped (fields.rs).
            if let Some(mut s) = template::Session::new(&p, 3) {
                let _ = s.selections();
                while s.step(true) {
                    let _ = s.selections();
                }
            }
        }
        let _ = template::indent_body(&body, &indent, "    ");
        let _ = template::indent_snippet(&body, &indent, "\t");
    }

    #[test]
    fn shell_words_round_trip(words in prop::collection::vec(tricky(), 0..6)) {
        // Control characters a terminal would show are kept too.
        let line = shellwords::join(&words);
        prop_assert_eq!(shellwords::split(&line), Ok(words));
    }

    #[test]
    fn shell_words_split_any_line(line in tricky()) {
        let _ = shellwords::split(&line);
    }

    #[test]
    fn vim_commands_of_any_text(cmd in tricky(), cur in 0usize..50, last in 0usize..50, vis in any::<bool>()) {
        let _ = vim::parse_substitute(&cmd);
        let _ = vim::parse_substitute(&format!("s{cmd}"));
        let visual = vis.then_some((cur.min(last), last));
        if let Ok((Some((a, b)), _)) = vim::parse_range(&cmd, cur, last, visual) {
            prop_assert!(a <= b, "{cmd:?}: {a}..{b}");
        }
    }

    #[test]
    fn clock_times_of_any_text(s in tricky(), h in any::<u32>(), m in any::<u32>()) {
        if let Some((h, m)) = clock::parse_hm(&s) {
            prop_assert!(h < 24 && m < 60);
            let _ = clock::status((h, m), Some((h, m)));
        }
        let _ = clock::parse_hm(&format!("{h}:{m}"));
    }

    /// Positions from a language server: anything maps into the text; ours map back exactly.
    #[test]
    fn lsp_positions(text in tricky(), line in any::<u32>(), ch in any::<u32>(), pos in 0usize..200) {
        let rope = Rope::from_str(&text);
        for enc in [textpos::Enc::Utf8, textpos::Enc::Utf16, textpos::Enc::from_name(Some("utf-32"))] {
            prop_assert!(textpos::from_lsp_in(&rope, (line, ch), enc) <= rope.len_chars());
            let p = pos.min(rope.len_chars());
            // Inside a CRLF there is no LSP position of its own.
            let crlf = p > 0 && rope.char(p - 1) == '\r' && rope.get_char(p) == Some('\n');
            if !crlf {
                prop_assert_eq!(textpos::from_lsp_in(&rope, textpos::to_lsp_in(&rope, p, enc), enc), p);
            }
        }
        let edits = vec![(((line % 8, ch % 8), (line % 5, ch % 30)), text.clone())];
        if let Some(changes) = textpos::edits_to_changes(&rope, &edits) {
            prop_assert!(changes.iter().all(|c| c.from <= c.to && c.to <= rope.len_chars()));
        }
        let (s, caret) = textpos::strip_snippet(&text);
        prop_assert!(caret <= s.chars().count());
    }

    #[test]
    fn packed_notes_of_any_bytes(bytes in prop::collection::vec(any::<u8>(), 0..200)) {
        if let Ok(files) = notes_pack::unpack(&bytes) {
            prop_assert!(files.iter().all(|(p, _)| notes_pack::safe_rel(p)));
            prop_assert_eq!(notes_pack::pack(&files), bytes.clone());
        }
        let _ = myde_core::notes::decode_embedded(&bytes);
    }

    #[test]
    fn fuzzy_search_and_words(q in tricky(), text in tricky(), regex in any::<bool>(), words in any::<bool>()) {
        let _ = fuzzy::score(&q, &text);
        let _ = fuzzy::rank(&q, text.split(' '));
        let _ = hippie::candidates(&text, text.chars().count() / 2, &q, &[q.as_str()]);
        let query = search::Query { text: q, case_sensitive: false, whole_words: words, regex };
        if let Ok(Some(re)) = query.compile() {
            let rope = Rope::from_str(&text);
            for (a, b) in search::find_query(&rope, &query, &re) {
                prop_assert!(a <= b && b <= rope.len_chars());
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(64), ..ProptestConfig::default() })]

    /// A file of any bytes loads; an editable one saves back exactly the bytes that were read.
    #[test]
    fn files_of_any_bytes_save_back_unchanged(bytes in prop::collection::vec(
        prop_oneof![4 => any::<u8>(), 1 => Just(b'\r'), 2 => Just(b'\n'), 2 => 0x20u8..0x7f], 0..400)) {
        let dir = std::env::temp_dir().join(format!("myde-qa-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.txt");
        std::fs::write(&path, &bytes).unwrap();
        let l = fileio::load(&path).unwrap();
        if l.read_only.is_none() && !l.mixed_endings {
            let saved = l.encoding.encode(&l.line_ending.apply(&l.text));
            prop_assert_eq!(saved, Some(bytes.clone()), "{:?} {:?}", l.encoding, l.line_ending);
        }
        // A crash journal of these bytes is read without panicking.
        let _ = journal::read(&path);
        let mut framed = (bytes.len() as u32).to_le_bytes().to_vec();
        framed.extend_from_slice(&myde_core::crc32::crc32(&bytes).to_le_bytes());
        framed.extend_from_slice(&bytes);
        std::fs::write(&path, &framed).unwrap();
        let _ = journal::read(&path);
    }
}

/// `author-time 9223372036854775807` with a positive zone overflowed (a debug-build panic).
#[test]
fn blame_dates_at_the_ends_of_time() {
    for (time, tz) in [(i64::MAX, i32::MAX), (i64::MIN, i32::MIN), (i64::MAX, 120), (i64::MIN, -120), (0, 0)] {
        assert!(!git::date(time, tz).is_empty());
    }
    let blame = format!("{} 1 1 1\nauthor A\nauthor-time {}\nauthor-tz +0200\n\tx\n", "a".repeat(40), i64::MAX);
    assert!(!git::parse_blame(&blame).commits[0].label().is_empty());
    assert_eq!(git::date(0, 0), "1970-01-01");
}

/// The property tests cover the languages built in: only C for `-p myde-core` alone, every one
/// with `--all-features` or in the workspace (myde switches them on).
#[test]
fn c_is_always_built() {
    assert!(lang::all().contains(&Lang::C));
}
