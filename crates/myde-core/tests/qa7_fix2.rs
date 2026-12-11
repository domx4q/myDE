//! QA round 7 (fix2): regression tests for the owner's decisions on open findings in myde-core.

use myde_core::fileio::save_atomic;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("myde-qa7-fix2-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

const OLD: &str = "int main(void) { return 0; }\n";

/// D5: saving in place (folder not writable, file writable) with too little room for the new
/// text (here the file size limit, as a full disk would) fails before the file is cut: the old
/// text stays whole instead of a truncated half of the new one.
#[test]
fn an_in_place_save_without_room_keeps_the_old_file() {
    if let Ok(path) = std::env::var("MYDE_QA7_FSIZE_CHILD") {
        // The child: at most 100 bytes per file, the signal for exceeding it ignored (as a
        // write error, like ENOSPC on a full disk).
        let lim = libc::rlimit { rlim_cur: 100, rlim_max: 100 };
        // SAFETY: plain syscalls on this process with valid arguments.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &lim), 0);
        }
        let r = save_atomic(std::path::Path::new(&path), "x".repeat(300).as_bytes());
        std::process::exit(if r.is_err() { 0 } else { 1 });
    }
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return; // root writes into the read-only folder anyway
    }
    let d = tmp("fsize");
    let p = d.join("a.c");
    fs::write(&p, OLD).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
    let st = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "an_in_place_save_without_room_keeps_the_old_file", "--test-threads=1"])
        .env("MYDE_QA7_FSIZE_CHILD", &p)
        .output()
        .unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    let after = fs::read_to_string(&p).unwrap();
    let _ = fs::remove_dir_all(&d);
    assert!(st.status.success(), "the save reports the failure: {st:?}");
    assert_eq!(after, OLD, "the file is not cut");
}

/// The in-place path itself still works: shrinking and growing (the reservation must not leave
/// the old length or zeros behind).
#[test]
fn an_in_place_save_still_shrinks_and_grows() {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let d = tmp("inplace");
    let p = d.join("a.c");
    fs::write(&p, OLD).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
    let short = save_atomic(&p, b"int x;\n").map(|s| s.len);
    let short_text = fs::read(&p).unwrap();
    let long = save_atomic(&p, "y".repeat(10_000).as_bytes()).map(|s| s.len);
    let long_text = fs::read(&p).unwrap();
    fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
    let _ = fs::remove_dir_all(&d);
    assert_eq!((short.unwrap(), short_text), (7, b"int x;\n".to_vec()));
    assert_eq!((long.unwrap(), long_text), (10_000, vec![b'y'; 10_000]));
}

// ---- C2: quadratic cases reachable only on constructed text; each must stay well below 1 s ----

use myde_core::{Lang, Rope};

/// Runs `f` on a thread with 8 MB of stack; fails if it takes 10 s or more. A hang guard with room
/// for the 2x slower Rust 1.85 debug build and slow CI runners (old unwrap: over 5 minutes).
fn without_hanging<T: Send + 'static>(what: &str, f: impl FnOnce() -> T + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            let _ = tx.send(f());
        })
        .unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or_else(|_| panic!("{what}: 10 s or more"))
}

/// Ctrl+B on a prototype followed by a long blank last line: trimming the end re-scanned the
/// line for every blank.
#[test]
fn is_declaration_with_a_long_blank_last_line_is_fast() {
    let text = format!("int f(void);\n{}", " ".repeat(200_000));
    assert!(without_hanging("is_declaration", move || {
        myde_core::signature::is_declaration(&Rope::from_str(&text), Lang::C, 4)
    }));
    // As before: a prototype with a comment and blanks after it; a call is none.
    let r = Rope::from_str("int g(int a);   // Prototyp\n   \nint main(void) { return g(1); }\n");
    assert!(myde_core::signature::is_declaration(&r, Lang::C, 4));
    assert!(!myde_core::signature::is_declaration(&r, Lang::C, r.to_string().find("g(1)").unwrap()));
}

/// Block start/end, collapse block, Vim `di{` in 100 000 unclosed `(`: every unclosed opener
/// scanned to the end for its partner.
#[test]
fn enclosing_with_many_unclosed_openers_is_fast() {
    let text = "(".repeat(100_000);
    let r = without_hanging("enclosing", move || {
        let rope = Rope::from_str(&text);
        let list = myde_core::brackets::scan(&rope, Lang::C);
        let end = rope.len_chars();
        myde_core::brackets::enclosing(&list, end, end, Some('{'))
    });
    assert_eq!(r, None);
}

/// The old way (`partner` per unclosed opener), for comparing results on many small inputs.
fn enclosing_slowly(list: &[(usize, char)], from: usize, to: usize, only: Option<char>) -> Option<(usize, usize)> {
    let open = |c: char| matches!(c, '(' | '[' | '{');
    let partner = |i: usize| {
        let mut depth = 0i32;
        for (j, b) in list.iter().enumerate().skip(i) {
            depth += if open(b.1) { 1 } else { -1 };
            if depth == 0 {
                return Some(j);
            }
        }
        None
    };
    let end = list.partition_point(|b| b.0 < from);
    let mut depth = 0i32;
    for i in (0..end).rev() {
        if !open(list[i].1) {
            depth += 1;
        } else if depth > 0 {
            depth -= 1;
        } else if let Some(j) = partner(i) {
            if list[j].0 >= to && only.is_none_or(|c| c == list[i].1) {
                return Some((list[i].0, list[j].0));
            }
        }
    }
    None
}

#[test]
fn enclosing_finds_what_it_found_before() {
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n) as usize
    };
    for _ in 0..3000 {
        let len = 1 + next(24);
        let text: String = (0..len).map(|_| ['(', ')', '[', ']', '{', '}', 'x'][next(7)]).collect();
        let rope = Rope::from_str(&text);
        let list = myde_core::brackets::scan(&rope, Lang::C);
        let from = next(len as u64 + 1);
        let to = from + next((len - from) as u64 + 1);
        for only in [None, Some('{'), Some('(')] {
            let want = enclosing_slowly(&list, from, to, only);
            assert_eq!(myde_core::brackets::enclosing(&list, from, to, only), want, "{text:?} {from} {to} {only:?}");
        }
    }
}

/// Unwrap inside 20 000 nested `if` blocks: every enclosing block built its whole body.
#[test]
fn unwrap_in_deep_nesting_is_fast() {
    let depth = 20_000;
    let text = format!("void f() {{\n{}x;\n{}}}\n", "if (a) {\n".repeat(depth), "}\n".repeat(depth));
    let n = without_hanging("unwrap", move || {
        let r = Rope::from_str(&text);
        myde_core::unwrap::options(&r, Lang::C, r.line_to_char(depth + 1), "    ").len()
    });
    assert!(n > 0);
    // As before in normal code: the inner `if` first, then the outer one.
    let text = "void f() {\n    if (a) {\n        if (b) {\n            x;\n        }\n    }\n}\n";
    let r = Rope::from_str(text);
    let names: Vec<String> =
        myde_core::unwrap::options(&r, Lang::C, text.find("x;").unwrap(), "    ").into_iter().map(|o| o.0).collect();
    assert_eq!(names, ["if auspacken", "if auspacken"]);
}

/// Safe Delete after 50 000 `x {}` on one line: every `{}` lexed the whole line again.
#[test]
fn decl_extent_after_many_brace_pairs_is_fast() {
    let text = format!("{}int y;", "x {} ".repeat(50_000));
    without_hanging("decl_extent", move || {
        let r = Rope::from_str(&text);
        let _ = myde_core::decl::decl_extent(&r, Lang::C, r.len_chars() - 2);
    });
    // As before: the struct body belongs to the typedef; after a function the next
    // declaration starts on its own.
    let text = "int f(void) { return 0; }\ntypedef struct {\n    int y;\n} punkt;\n";
    let r = Rope::from_str(text);
    let e = myde_core::decl::decl_extent(&r, Lang::C, text.find("punkt").unwrap()).unwrap();
    assert_eq!(e.from, text.find("typedef").unwrap(), "{e:?}");
    // The cap: up to 4 bodies before the name as before, from 5 on "no declaration".
    let at = |k: usize| {
        let r = Rope::from_str(&format!("{}int y;", "x {} ".repeat(k)));
        myde_core::decl::decl_extent(&r, Lang::C, r.len_chars() - 2).map(|e| (e.from, e.to))
    };
    assert_eq!(at(4), Ok((0, 26)));
    assert_eq!(at(5), Err(myde_core::decl::DeclError::Unknown));
}

/// A recursive make's output with 60 000 `Leaving directory` lines that match nothing: each
/// searched the whole stack.
#[test]
fn make_dirs_with_many_unmatched_leaves_is_fast() {
    let n = 60_000;
    let mut lines: Vec<String> = (0..n).map(|i| format!("make[1]: Entering directory '/p/d{i}'")).collect();
    lines.extend((0..n).map(|i| format!("make[1]: Leaving directory '/q/e{i}'")));
    let len = without_hanging("make_dirs", move || {
        myde_core::build::make_dirs(lines.iter().enumerate().map(|(i, l)| (i, l.as_str()))).len()
    });
    assert_eq!(len, 2 * n);
    // As before: `make -j` leaves in any order.
    let out = [
        "make[1]: Entering directory '/p/a'",
        "make[2]: Entering directory '/p/a/b'",
        "make[2]: Entering directory '/p/a/c'",
        "make[2]: Leaving directory '/p/a/b'",
        "make[2]: Leaving directory '/p/a/c'",
    ];
    let dirs = myde_core::build::make_dirs(out.iter().copied().enumerate());
    let last: Vec<Option<String>> = dirs.into_iter().map(|d| d.1.map(|p| p.display().to_string())).collect();
    assert_eq!(last[3].as_deref(), Some("/p/a/c"));
    assert_eq!(last[4].as_deref(), Some("/p/a"));
}

/// Extract Function inside 15 000 nested blocks: the loop search went through all pairs for
/// each block outward.
#[test]
fn extract_in_deep_nesting_is_fast() {
    let depth = 15_000;
    let text = format!("void f() {{\n{}x;\n{}}}\n", "{\n".repeat(depth), "}\n".repeat(depth));
    without_hanging("extract nested", move || {
        let _ = myde_core::extract::region(&Rope::from_str(&text), Lang::C, depth + 1, depth + 1);
    });
}

/// The function body is found among other top-level blocks (a struct before it).
#[test]
fn extract_in_the_second_top_level_block() {
    let t = "struct s { int a; };\nvoid f(void) {\n    g();\n}\n";
    let r = myde_core::extract::region(&Rope::from_str(t), Lang::C, 2, 2).unwrap();
    assert_eq!(r.fn_open, t.find("{\n").unwrap());
}

/// Extract Function after 15 000 labels: each label searched the body for its gotos.
#[test]
fn extract_after_many_labels_is_fast() {
    let labels: String = (0..15_000).map(|i| format!("l{i}: ;\n")).collect();
    let text = format!("void f() {{\n{labels}x;\n}}\n");
    without_hanging("extract labels", move || {
        let _ = myde_core::extract::region(&Rope::from_str(&text), Lang::C, 15_001, 15_001);
    });
    // As before: a label of the lines that a goto outside jumps to stops it; a goto back
    // around them is a loop.
    let lbl = "void f(void) {\n    goto x;\nx:\n    g();\n}\n";
    assert!(myde_core::extract::region(&Rope::from_str(lbl), Lang::C, 2, 3).is_err());
    let back = "int main(void) {\n    int last = 0, i = 0;\nagain:\n    g(last);\n    last = i;\n    i++;\n    if (i < 3)\n        goto again;\n    return 0;\n}\n";
    let r = myde_core::extract::region(&Rope::from_str(back), Lang::C, 4, 4).unwrap();
    assert_eq!(r.loop_start, Some(back.find("again:").unwrap()));
}

// ---- MC3/F1: shell keywords only where a command starts ----

/// The words of `line` the shell lexer marks as keywords.
#[cfg(feature = "lang-shell")]
fn shell_keywords(line: &str) -> Vec<String> {
    use myde_core::lexer::{LexState, Tok, lex_line};
    let sh = Lang::from_name("sh").unwrap();
    let chars: Vec<char> = line.chars().collect();
    lex_line(sh, line, LexState::Normal)
        .0
        .iter()
        .filter(|s| s.tok == Tok::Keyword)
        .map(|s| chars[s.start..s.end].iter().collect())
        .collect()
}

#[cfg(feature = "lang-shell")]
#[test]
fn shell_keywords_only_in_command_position() {
    let kw = |line: &str| shell_keywords(line).join(" ");
    // Arguments are words like any other.
    assert_eq!(kw("echo then"), "echo");
    assert_eq!(kw("printf '%s\\n' do done fi else elif esac"), "printf");
    assert_eq!(kw("git log --until yesterday"), "");
    assert_eq!(kw("x=$(basename $f) # then"), "");
    // Where a command starts: line start, after `;`, `&&`, `||`, `|`, `&`, `(`, `{`, `!`, `)` of a
    // case pattern and after the words that are followed by a command.
    assert_eq!(kw("if true; then"), "if true then");
    assert_eq!(kw("  fi"), "fi");
    assert_eq!(kw("for i in 1 2; do echo $i; done"), "for in do echo done");
    assert_eq!(kw("while read -r l; do :; done < f"), "while read do done");
    assert_eq!(kw("[ -f x ] && if a; then b; fi || until c; do d; done"), "if then fi until do done");
    assert_eq!(kw("x=$(if a; then echo y; else echo n; fi)"), "if then echo else echo fi");
    assert_eq!(kw("a | while read l; do :; done & wait"), "while read do done wait");
    assert_eq!(kw("( if a; then b; fi ); { if c; then d; fi; }"), "if then fi if then fi");
    assert_eq!(kw("if ! then_x; then :; fi"), "if then fi");
    assert_eq!(kw("then if a; then b; fi"), "then if then fi");
    assert_eq!(kw("  a) if b; then c; fi ;;"), "if then fi");
    assert_eq!(kw("esac"), "esac");
    assert_eq!(kw("else echo x"), "else echo");
    // Found in /usr/bin (pass, wx-config): the end of one compound command, `for name do`.
    assert_eq!(kw("\tesac done"), "esac done");
    assert_eq!(kw("if a; then { b; } else c; fi"), "if then else fi");
    assert_eq!(kw("for arg do"), "for do");
    assert_eq!(kw("dd if=/dev/zero of=x"), "");
}

#[cfg(feature = "lang-shell")]
#[test]
fn enter_after_a_keyword_as_argument_keeps_the_indent() {
    use myde_core::edit::enter;
    use myde_core::testutil::{run_in, st};
    let en = |s: &str| run_in("t.sh", s, |d| Some(enter(d, &st())));
    assert_eq!(en("echo then|"), "echo then\n|");
    assert_eq!(en("echo do|"), "echo do\n|");
    assert_eq!(en("printf '%s' else|"), "printf '%s' else\n|");
    // As before.
    assert_eq!(en("if true; then|"), "if true; then\n    |");
    assert_eq!(en("while :; do|"), "while :; do\n    |");
    assert_eq!(en("[ -n \"$x\" ] && if a; then|"), "[ -n \"$x\" ] && if a; then\n    |");
    assert_eq!(en("else|"), "else\n    |");
}

// ---- C1: the paste cap measures what paste inserts ----

/// `paste_len` is exactly what `paste` inserts: one or more carets, lines spread over the carets
/// or the whole text at each, whole lines with and without a final line break, CRLF.
#[test]
fn paste_len_is_what_paste_inserts() {
    use myde_core::edit::{paste, paste_len};
    use myde_core::testutil::doc;
    let docs = ["|", "a|b", "x|\ny|\nz|", "|1\n|2", "[ab]|\n[cd]|"];
    let texts = ["", "q", "a\nb", "a\nb\n", "a\nb\nc", "one\r\ntwo", "a\r\nb\r\nc\r\n", "äö\nü"];
    for marked in docs {
        let d = doc(marked);
        for text in texts {
            for whole in [false, true] {
                let inserted: usize = paste(&d, text, whole).tx.changes().iter().map(|c| c.text.chars().count()).sum();
                assert_eq!(paste_len(&d, text, whole), inserted, "{marked:?} {text:?} whole={whole}");
            }
        }
    }
    // One caret takes the text as it is, also in whole-line mode without a final break.
    let one: Vec<String> = paste(&doc("|x"), "q", true).tx.changes().iter().map(|c| c.text.clone()).collect();
    assert_eq!(one, ["q"]);
}

/// The argument ranges stay trimmed at both ends after the one-step trim of trailing blanks.
#[test]
fn argument_parts_are_trimmed_at_both_ends() {
    let parts = |t: &str| {
        let r = Rope::from_str(t);
        let (open, close) = (t.find('(').unwrap(), t.rfind(')').unwrap());
        myde_core::signature::parts(&r, Lang::C, open, close)
            .into_iter()
            .map(|(a, b)| r.slice(a..b).to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(parts("f(a   , b /* x */  ,\n   c \t)"), ["a", "b", "c"]);
    assert_eq!(parts("f( x  // y\n )"), ["x"]);
    assert_eq!(parts("f(   )"), Vec::<String>::new());
    assert_eq!(parts("f(a,  )"), ["a", ""]);
    // A blank argument at the very end of a file: trimming must stop there.
    let t = "int g(int a)   ";
    assert!(!without_hanging("trailing blanks", move || myde_core::signature::is_declaration(
        &Rope::from_str(t),
        Lang::C,
        4
    )));
}
