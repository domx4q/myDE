//! QA: random C-like text (quotes, comments, brackets, CRLF, tabs, wide and combining chars)
//! through the text analyses of myde-core. None of them may panic, whatever the input.

use myde_core::lang::{self, Lang};
use myde_core::{Rope, brackets, decl, diff, folds, lexer, signature, textpos, vim};
use proptest::prelude::*;

/// Pieces that tend to trigger edge cases in a C lexer or parser.
const PIECES: &[&str] = &[
    "a",
    "x1",
    "int",
    "main",
    "return",
    "if",
    "else",
    "for",
    "while",
    "do",
    "struct",
    "#",
    "#include",
    "#define",
    "#if 0",
    "#endif",
    "<",
    ">",
    "\"",
    "'",
    "\\",
    "/",
    "*",
    "/*",
    "*/",
    "//",
    "(",
    ")",
    "{",
    "}",
    "[",
    "]",
    ";",
    ",",
    "=",
    "+",
    "-",
    "&",
    ".",
    ":",
    "?",
    "!",
    "0",
    "42",
    "1e+5",
    "0x1f",
    " ",
    "  ",
    "\t",
    "\n",
    "\r\n",
    "\r",
    "ä",
    "😀",
    "漢",
    "e\u{301}",
    "\u{200b}",
    "`",
    "$",
    "@",
    "r#\"",
    "\"\"\"",
    "'''",
    "```",
    "~~~",
    "- ",
    "1. ",
    "> ",
    "| a | b |",
    "|---|",
    "**",
    "_",
    "[l](u)",
    "\\\n",
    "${",
    "$(",
];

fn text() -> impl Strategy<Value = String> {
    proptest::collection::vec(proptest::sample::select(PIECES), 0..40).prop_map(|v| v.concat())
}

fn langs() -> Vec<Lang> {
    lang::all()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: std::env::var("PROPTEST_CASES").ok().and_then(|c| c.parse().ok()).unwrap_or(400), ..ProptestConfig::default() })]

    #[test]
    fn lexer_never_panics_and_spans_stay_in_the_line(t in text()) {
        for l in langs() {
            let mut state = lexer::LexState::Normal;
            for line in t.split('\n') {
                let n = line.chars().count();
                let (spans, next) = lexer::lex_line(l, line, state);
                for s in &spans {
                    prop_assert!(s.start < s.end && s.end <= n, "{:?} {:?} {:?}", l.id, line, s);
                }
                state = next;
            }
            let rope = Rope::from_str(&t);
            let _ = lexer::line_states(l, &rope);
        }
    }

    #[test]
    fn structure_and_declarations_never_panic(t in text()) {
        let rope = Rope::from_str(&t);
        for l in langs() {
            let s = decl::structure(&rope, l);
            let list = brackets::scan(&rope, l);
            let _ = folds::regions(&rope, l, &list);
            for pos in 0..=rope.len_chars() {
                let _ = decl::decl_extent(&rope, l, pos);
                let _ = decl::function_body(&rope, l, pos);
                let _ = signature::call_parens_in(&rope, &s, pos);
                let _ = signature::is_declaration_in(&rope, &s, pos);
                let _ = brackets::matching(&list, pos);
                let _ = vim::match_pair(&rope, &list, pos);
            }
        }
    }

    #[test]
    fn vim_motions_and_objects_never_panic(t in text(), count in proptest::option::of(1usize..5)) {
        let rope = Rope::from_str(&t);
        let list = brackets::scan(&rope, Lang::C);
        let motions = [
            vim::Motion::Left, vim::Motion::Right, vim::Motion::LineDown, vim::Motion::LineUp,
            vim::Motion::Line, vim::Motion::WordFwd(false), vim::Motion::WordFwd(true),
            vim::Motion::WordBack(false), vim::Motion::WordBack(true), vim::Motion::WordEnd(false),
            vim::Motion::WordEnd(true), vim::Motion::WordEndBack(false), vim::Motion::WordEndBack(true),
            vim::Motion::LineStart, vim::Motion::FirstNonBlank, vim::Motion::LineEnd,
            vim::Motion::FirstLine, vim::Motion::LastLine, vim::Motion::Find('a', true, false),
            vim::Motion::Find('a', false, true), vim::Motion::ParaFwd, vim::Motion::ParaBack,
        ];
        let len = rope.len_chars();
        for pos in 0..=len {
            for m in motions {
                for op in [false, true] {
                    if let Some(p) = vim::target(&rope, pos, m, count, op) {
                        prop_assert!(p <= len, "{m:?} from {pos} to {p} past {len}");
                    }
                }
            }
            let _ = vim::word_fwd_op(&rope, pos, false, count.unwrap_or(1));
            let _ = vim::clamp_normal(&rope, pos);
            let _ = vim::increment(&rope, pos, 1);
            let _ = vim::increment(&rope, pos, i64::MIN);
            for obj in [vim::Object::Word(false), vim::Object::Word(true), vim::Object::Pair('('),
                vim::Object::Pair('{'), vim::Object::Pair('['), vim::Object::Pair('<'),
                vim::Object::Quote('"'), vim::Object::Quote('\''), vim::Object::Para] {
                for around in [false, true] {
                    if let Some((a, b, _)) = vim::object_range(&rope, pos, obj, around, &list) {
                        prop_assert!(a <= b && b <= len, "{obj:?} {around} at {pos}: {a}..{b}");
                    }
                }
            }
        }
    }

    #[test]
    fn ex_commands_never_panic(cmd in "[%.$'<>,+\\-0-9s/gi\\\\a-zä]{0,16}") {
        let _ = vim::parse_range(&cmd, 3, 10, Some((1, 2)));
        let _ = vim::parse_range(&cmd, 0, 0, None);
        let _ = vim::parse_substitute(&cmd);
        let _ = vim::replacement(&cmd);
    }

    #[test]
    fn diffs_never_panic(a in text(), b in text()) {
        let hs = diff::hunks(&a, &b);
        let _ = diff::diff_lines(&a, &b);
        let _ = diff::gutter_marks(&hs);
        for h in &hs {
            let (from, to, _) = diff::rollback(&a, &b, h);
            prop_assert!(from <= to && to <= b.chars().count());
        }
    }

    #[test]
    fn rolling_back_every_hunk_restores_the_old_text(
        a in proptest::collection::vec(proptest::sample::select(vec!["a", "b", "}", "", "ä😀"]), 0..10),
        b in proptest::collection::vec(proptest::sample::select(vec!["a", "b", "}", "", "ä😀"]), 0..10),
        ea: bool, eb: bool,
    ) {
        let old = a.join("\n") + if ea { "\n" } else { "" };
        let new = b.join("\n") + if eb { "\n" } else { "" };
        let mut text: Vec<char> = new.chars().collect();
        // Last hunk first: the earlier ones keep their places.
        for h in diff::hunks(&old, &new).iter().rev() {
            let (from, to, put) = diff::rollback(&old, &new, h);
            text.splice(from..to, put.chars());
        }
        let back: String = text.into_iter().collect();
        // A different last line break alone is no changed line: only a hunk at the end restores it.
        prop_assert_eq!(back.lines().collect::<Vec<_>>(), old.lines().collect::<Vec<_>>());
        if old.ends_with('\n') == new.ends_with('\n') {
            prop_assert_eq!(back, old);
        }
    }

    #[test]
    fn loading_and_saving_unchanged_keeps_every_byte(
        parts in proptest::collection::vec(proptest::sample::select(vec![
            &b"a"[..], b"\n", b"\r\n", b"\r", b"\r\r\n", "ä".as_bytes(), b"\xe4", b"\xff", b"\t", "😀".as_bytes(),
        ]), 0..20),
    ) {
        use myde_core::fileio;
        let bytes = parts.concat();
        let dir = std::env::temp_dir().join(format!("myde-qa-io-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("x.c");
        std::fs::write(&f, &bytes).unwrap();
        let l = fileio::load(&f).unwrap();
        let mixed = l.mixed_endings;
        let d = myde_core::Document::from_loaded(f.clone(), l);
        let back = d.encoding.encode(&d.contents()).expect("what was read can be written");
        // Mixed line endings are unified on purpose (the editor warns); all else stays as it was.
        if !mixed {
            prop_assert_eq!(back, bytes);
        }
    }

    #[test]
    fn lsp_positions_round_trip(t in text()) {
        let rope = Rope::from_str(&t);
        for enc in [textpos::Enc::Utf8, textpos::Enc::Utf16, textpos::Enc::Utf32] {
            for pos in 0..=rope.len_chars() {
                prop_assert_eq!(textpos::from_lsp_in(&rope, textpos::to_lsp_in(&rope, pos, enc), enc), pos);
            }
        }
    }

    #[test]
    fn lsp_positions_stay_in_the_text(t in text(), line in 0u32..12, ch in 0u32..40) {
        let rope = Rope::from_str(&t);
        for enc in [textpos::Enc::Utf8, textpos::Enc::Utf16, textpos::Enc::Utf32] {
            let p = textpos::from_lsp_in(&rope, (line, ch), enc);
            prop_assert!(p <= rope.len_chars());
            let _ = textpos::to_lsp_in(&rope, p, enc);
        }
        let _ = textpos::strip_snippet(&t);
    }

    #[test]
    fn shell_words_round_trip(words in proptest::collection::vec(".{0,6}", 0..5)) {
        use myde_core::shellwords::{join, split};
        // `split` drops empty words only when they are not quoted: `join` quotes them.
        prop_assert_eq!(split(&join(&words)), Ok(words));
    }

    #[test]
    fn markdown_renders_any_text_at_any_width(t in text(), width in 0usize..30) {
        let r = myde_core::markdown::render(&t, width);
        let n = r.lines.len();
        let _ = r.texts();
        if n > 0 {
            let _ = r.copy(0, n - 1);
        }
        let _ = r.copy(n, n + 3);
        // The reading view cuts nothing: every line fits (wide chars need two cells; the
        // terminal drops control chars, which code blocks keep).
        if width >= 2 {
            for t in r.texts() {
                let shown: String = t.chars().filter(|c| !c.is_control()).collect();
                prop_assert!(unicode_width::UnicodeWidthStr::width(shown.as_str()) <= width, "width {}: {:?}", width, t);
            }
        }
    }

    #[test]
    fn refactorings_never_panic(t in text()) {
        use myde_core::{constant, extract, surround, unwrap};
        let rope = Rope::from_str(&t);
        let lines = rope.len_lines();
        for l in langs() {
            for first in 0..lines {
                for last in first..lines.min(first + 3) {
                    if let Ok(r) = extract::region(&rope, l, first, last) {
                        let _ = extract::names(&rope, l, &r);
                        let _ = extract::build(&rope, l, &r, &[], "f", "    ");
                    }
                    for (k, _) in surround::KINDS {
                        let _ = surround::surround(&rope, first, last, k, "    ");
                    }
                }
            }
            let len = rope.len_chars();
            for pos in 0..=len {
                let _ = unwrap::options(&rope, l, pos, "\t");
                let _ = constant::literal_at(&rope, l, pos, (pos + 2).min(len));
            }
            let _ = myde_core::todo::find(&t, l);
            let _ = myde_core::symbols::scan_lang(l, &t);
        }
        let _ = constant::define_at(&rope);
        let _ = constant::occurrences(&rope, Lang::C, "42");
    }

    #[test]
    fn line_parsers_never_panic(t in text()) {
        use myde_core::{build, clock, fuzzy, git, hippie, libc, locations, shellwords, template};
        for line in t.lines() {
            let _ = locations::find(line);
            let _ = locations::undefined_reference(line);
            let _ = libc::open_call(line);
            let _ = libc::parameter_ranges(line);
            let _ = clock::parse_hm(line);
            let _ = shellwords::split(line);
            let _ = fuzzy::score(line, &t);
            let _ = fuzzy::score(&t, line);
            let _ = signature::param_name(line);
            let _ = signature::side_effect(line);
            let _ = decl::needs_parens(line);
        }
        let _ = locations::count(&t.lines().map(str::to_string).collect::<Vec<_>>());
        let _ = git::parse_status(t.as_bytes());
        let _ = git::parse_blame(&t);
        let _ = git::risky_config(t.as_bytes());
        let _ = hippie::words(&t);
        for at in 0..=t.len() {
            if t.is_char_boundary(at) {
                let _ = hippie::candidates(&t, at, "a", &[&t]);
            }
        }
        let _ = template::parse(&t);
        let _ = template::indent_body(&t, "  ", "\t");
        let _ = template::indent_snippet(&t, "  ", "\t");
        let _ = build::has_main(&t);
        let _ = build::quoted_includes(&t);
        let _ = build::safe_compile_flags(&t, std::path::Path::new("/tmp"));
        let re = myde_core::search::Regex::new("(a)(?P<b>x)").expect("valid");
        let _ = myde_core::search::template(&re, &t);
        let _ = myde_core::notes_pack::unpack(t.as_bytes());
    }
}
