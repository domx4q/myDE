//! C without a running clangd (Spec 15.2): Ctrl+B from the own scanner, errors from
//! `gcc -fsyntax-only` on the unsaved text. Shell scripts likewise get shellcheck's findings, or
//! `bash -n`'s syntax errors where shellcheck is missing.

use crate::app::App;
use crate::docview::Diag;
use myde_core::symbols::{SymKind, first_ident};
use myde_core::text::word_at;
use myde_core::textpos::{CompletionItem, Enc, from_lsp_in};
use myde_core::{Lang, Rope};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Pause after the last key before gcc looks at the text.
const IDLE: Duration = Duration::from_millis(500);
/// A check taking longer is killed.
const GCC_LIMIT: Duration = Duration::from_secs(10);
/// Chars of a file whose words offline completion still offers (exam files have a few thousand).
const WORD_SCAN_MAX: usize = 1_000_000;

impl App {
    /// Ctrl+B without a server: `#include "x.h"` opens the file, a project symbol jumps to its
    /// definition, any other name to its first use in the function around the caret – for
    /// locals and parameters that is their declaration.
    pub(crate) fn goto_declaration_offline(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let (rope, path, lang) = (dv.doc.rope(), dv.doc.path.clone(), dv.doc.lang);
        let head = dv.doc.sels().primary().head;
        let line = rope.char_to_line(head);
        let text = rope.line(line).to_string();
        let c = matches!(lang.id, "c" | "cpp");
        if let Some(name) = included(&text).filter(|_| c) {
            let dirs = [path.parent().map(PathBuf::from), Some(self.root.clone())];
            if let Some(file) = dirs.into_iter().flatten().map(|d| d.join(name)).find(|f| f.is_file()) {
                return self.go_to_place_in(file, (0, 0), Enc::Utf32);
            }
        }
        let (a, b) = word_at(rope, head);
        let word: String = rope.slice(a..b).to_string();
        if word.is_empty() || word.starts_with(|c: char| c.is_ascii_digit()) {
            return self.set_status("Kein Name am Caret");
        }
        // Declared like in C (`int x`): elsewhere two words in a row mean something else (`of x`).
        if let Some(at) = local_declaration(rope, lang, &word, a).filter(|_| c) {
            let l = rope.char_to_line(at);
            return self.go_to_place_in(path, (l as u32, (at - rope.line_to_char(l)) as u32), Enc::Utf32);
        }
        let syms = if c { self.c_symbols() } else { self.symbols_like(lang) };
        // In this file first, so a static helper wins over a namesake elsewhere.
        let found =
            syms.iter().filter(|(_, s)| s.name == word).min_by_key(|(p, s)| (*p != path, s.kind == SymKind::Prototype));
        if let Some((p, s)) = found {
            return self.go_to_place_in(p.clone(), (s.line as u32, s.col as u32), Enc::Utf32);
        }
        let start = syms
            .iter()
            .filter(|(p, s)| *p == path && s.kind == SymKind::Function && s.line <= line)
            .map(|(_, s)| s.line)
            .max()
            .unwrap_or(0);
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let lines = (start..=line).map(|l| rope.line(l).to_string()).collect::<Vec<_>>();
        match first_ident(lang, lines.iter().map(String::as_str), &word) {
            Some((l, c)) if (start + l, c) != (line, a - rope.line_to_char(line)) => {
                self.go_to_place_in(path, ((start + l) as u32, c as u32), Enc::Utf32);
            }
            _ => {
                let without = match self.lsp.is_ready_for(&path) {
                    true => String::new(),
                    false => format!(" (ohne {})", self.lsp.name_for(&path)),
                };
                self.set_status(format!("Keine Deklaration von „{word}“ gefunden{without}"))
            }
        }
    }
}

/// The last declaration of `word` before `at` in the function around it (`int x`, `char *x`): a
/// local or parameter hides a global namesake. `None` outside functions and on the declaration.
fn local_declaration(rope: &Rope, lang: Lang, word: &str, at: usize) -> Option<usize> {
    // The function's `{`: the outermost one still open at `at`.
    let mut open = Vec::new();
    for &(p, c) in myde_core::decl::structure(rope, lang).0.iter().take_while(|t| t.0 < at) {
        match c {
            '{' => open.push(p),
            '}' => drop(open.pop()),
            _ => {}
        }
    }
    let brace = *open.first()?;
    // Its head: back to the end of what stands before.
    let mut from = brace;
    while from > 0 && !matches!(rope.char(from - 1), ';' | '}') {
        from -= 1;
    }
    let text: Vec<char> = rope.slice(from..at).chars().collect();
    let lines = rope.slice(from..at).to_string();
    let base = Rope::from_str(&lines);
    let declared = |i: usize| {
        let mut p = i;
        let back = |p: &mut usize, f: &dyn Fn(char) -> bool| {
            let end = *p;
            while *p > 0 && f(text[*p - 1]) {
                *p -= 1;
            }
            text[*p..end].iter().collect::<String>()
        };
        let stars = back(&mut p, &|c| c.is_whitespace() || c == '*').contains('*');
        let ty = back(&mut p, &myde_core::text::is_word_char);
        if ty.is_empty() || ["return", "goto", "case", "else", "sizeof", "do"].contains(&ty.as_str()) {
            return false;
        }
        back(&mut p, &char::is_whitespace);
        // `= a * x` is a product: a type starts a statement or parameter, or follows another word.
        !stars || p == 0 || matches!(text[p - 1], ';' | '{' | '}' | '(' | ',') || text[p - 1].is_alphabetic()
    };
    let hits = myde_core::decl::word_hits(&lines, lang, word);
    let at = hits.into_iter().map(|(l, c)| base.line_to_char(l) + c).rfind(|&i| declared(i))?;
    // At file level: the function's own name is no local.
    let called = rope.slice(from + at..).chars().skip(word.chars().count()).find(|c| !c.is_whitespace()) == Some('(');
    (!called).then_some(from + at)
}

/// `"x.h"` of a line `#include "x.h"`.
fn included(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start().strip_prefix("include")?.trim_start();
    let rest = rest.strip_prefix('"')?;
    Some(&rest[..rest.find('"')?])
}

impl App {
    /// The only definition in the project of the C function whose prototype stands at `at` of `path`,
    /// unless `from` (the caret) is on it: from there Ctrl+B goes to the prototype.
    pub(crate) fn definition_of_prototype(
        &mut self,
        path: &Path,
        at: (u32, u32),
        from: &(PathBuf, usize),
    ) -> Option<(PathBuf, (u32, u32))> {
        if Lang::from_path(path) != Lang::C || Lang::from_path(&from.0) != Lang::C {
            return None;
        }
        let line = self.docs.iter().find(|d| d.doc.path == from.0).map(|d| d.doc.rope().char_to_line(from.1))?;
        let rope = match self.docs.iter().find(|d| d.doc.path == path) {
            Some(d) => d.doc.rope().clone(),
            None => Rope::from_str(&crate::refactor::disk_text(path, WORD_SCAN_MAX as u64)?),
        };
        let (a, b) = word_at(&rope, from_lsp_in(&rope, at, self.lsp.enc_of(path)));
        let (_, close) = myde_core::signature::call_parens(&rope, Lang::C, a)?;
        if !myde_core::signature::is_declaration(&rope, Lang::C, a)
            || crate::signature::definition_body(&rope, Lang::C, close).is_some()
        {
            return None;
        }
        let name = rope.slice(a..b).to_string();
        let syms = self.c_symbols();
        let mut found = syms.iter().filter(|(_, s)| s.kind == SymKind::Function && s.name == name);
        let (file, def) = found.next().filter(|_| found.next().is_none())?;
        (*file != from.0 || def.line != line).then(|| (file.clone(), (def.line as u32, def.col as u32)))
    }

    /// The project's symbols from C files (Python `def`s and the like do not count in C).
    fn c_symbols(&mut self) -> Vec<(PathBuf, myde_core::symbols::Symbol)> {
        let mut syms = self.project_symbols();
        syms.retain(|(p, _)| Lang::from_path(p) == Lang::C);
        syms
    }

    /// The project's symbols of one language (JavaScript and TypeScript use each other's).
    fn symbols_like(&mut self, lang: Lang) -> Vec<(PathBuf, myde_core::symbols::Symbol)> {
        let js = |l: Lang| matches!(l.id, "javascript" | "typescript");
        let mut syms = self.project_symbols();
        syms.retain(|(p, _)| {
            let l = Lang::from_path(p);
            l == lang || (js(l) && js(lang))
        });
        syms
    }

    /// No gcc check is running (tests wait for it).
    pub fn syntax_job_idle(&self) -> bool {
        self.syntax_job.is_none()
    }

    /// Starts gcc on the next C file that changed since its last check and has no server, and
    /// takes over the result of the running check.
    pub(crate) fn tick_syntax(&mut self, now: Instant) {
        if let Some((path, version, rx)) = &self.syntax_job {
            match rx.try_recv() {
                Ok(out) => {
                    let (path, version) = (path.clone(), *version);
                    self.syntax_job = None;
                    self.apply_syntax(&path, version, &out);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.syntax_job = None,
            }
        }
        let due = self.docs.iter().position(|dv| {
            (dv.doc.lang == Lang::C || dv.doc.lang.id == CPP || dv.doc.lang.id == SHELL)
                && dv.note.is_none()
                && dv.syntax_version != Some(dv.doc.version())
                && dv.last_edit.is_none_or(|t| now.saturating_duration_since(t) >= IDLE)
                && self.lsp.lacks_server(&dv.doc.path)
        });
        let Some(i) = due else { return };
        let dv = &mut self.docs[i];
        let version = dv.doc.version();
        dv.syntax_version = Some(version);
        let path = dv.doc.path.clone();
        let text = dv.doc.rope().to_string();
        let dir = path.parent().map(PathBuf::from).unwrap_or_else(|| self.root.clone());
        let cpp = dv.doc.lang.id == CPP;
        let argv =
            if dv.doc.lang.id == SHELL { shell_check_argv(&text) } else { self.gcc_check_argv(&path, &dir, cpp) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Some(out) = check_output(&argv, &dir, text) {
                let _ = tx.send(out);
            }
        });
        self.syntax_job = Some((path, version, rx));
    }
}

/// Runs a syntax check with `text` on stdin and returns what it printed: stderr (gcc, `bash -n`)
/// followed by stdout (shellcheck writes its findings there). None when it cannot start.
fn check_output(argv: &[String], dir: &std::path::Path, text: String) -> Option<String> {
    // English like the build: the parser looks for `error:`/`warning:`.
    let mut child = Command::new(myde_core::paths::program(argv.first()?))
        .args(&argv[1..])
        .current_dir(dir)
        .env("LC_MESSAGES", "C")
        .env_remove("LC_ALL")
        // Own process group: cc1 and the like die with gcc and release the pipe.
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        std::thread::spawn(move || stdin.write_all(text.as_bytes()));
    }
    // Both pipes are drained at once: a full one would block the check.
    let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut s);
            }
            s
        })
    };
    let stderr = read(child.stderr.take().map(|p| Box::new(p) as _));
    let stdout = read(child.stdout.take().map(|p| Box::new(p) as _));
    // `#include "/dev/tty"` and the like must not stop all later checks.
    crate::clipboard::wait_with_timeout(&mut child, GCC_LIMIT);
    // SAFETY: plain kill(2) on the group this call created; its leader is reaped already.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let mut out = stderr.join().ok()?;
    out += &stdout.join().ok()?;
    Some(out)
}

const SHELL: &str = "shellscript";
/// C++ without clangd: g++ checks it like gcc checks C.
const CPP: &str = "cpp";

/// Shell named in the `#!` line (`sh`, `bash`, `dash`, `ksh`), else bash.
fn shell_dialect(text: &str) -> &'static str {
    let first = text.lines().next().unwrap_or("");
    let Some(rest) = first.strip_prefix("#!") else { return "bash" };
    let mut words = rest.split_whitespace();
    let mut prog = words.next().and_then(|p| p.rsplit('/').next()).unwrap_or("");
    if prog == "env" {
        prog = words.find(|w| !w.starts_with('-')).unwrap_or("");
    }
    ["sh", "bash", "dash", "ksh"].into_iter().find(|s| *s == prog).unwrap_or("bash")
}

/// shellcheck on stdin in gcc format (`-:3:5: error: … [SC1072]`), else the shell's own syntax
/// check (`bash: line 3: syntax error …`). Never runs the script.
fn shell_check_argv(text: &str) -> Vec<String> {
    let dialect = shell_dialect(text);
    if myde_core::paths::on_path("shellcheck") {
        ["shellcheck", "--norc", "-f", "gcc", "-s", dialect, "-"].map(String::from).to_vec()
    } else {
        // dash has no `bash -n` wording but the same option.
        let sh = if dialect == "sh" { "sh" } else { dialect };
        vec![sh.to_string(), "-n".into()]
    }
}

impl App {
    /// `gcc -fsyntax-only` for the unsaved text of C file `path` (`cpp`: `g++` for C++).
    fn gcc_check_argv(&self, path: &std::path::Path, dir: &std::path::Path, cpp: bool) -> Vec<String> {
        // Like clangd: the subproject's compile_flags.txt (include folders of GTK and the like).
        let project = myde_core::build::subproject(path, &self.root);
        // Its compiler options too, but of what it adds only flags that cannot run programs:
        // checking happens on opening a file of a foreign project.
        let (mut opts, _) = crate::buildopts::load(&project);
        opts.add = myde_core::build::safe_compile_flags(&opts.add.join("\n"), &project);
        let mut argv = vec![if cpp { self.config.build.cxx.clone() } else { self.config.build.cc.clone() }];
        argv.extend(opts.apply(&self.config.build).cflags);
        // At most 64 KB: a planted link to /dev/zero must not eat the memory.
        let mut flags = String::new();
        if std::fs::File::open(project.join("compile_flags.txt"))
            .and_then(|f| std::io::Read::read_to_string(&mut std::io::Read::take(f, 1 << 16), &mut flags))
            .is_ok()
        {
            argv.extend(myde_core::build::safe_compile_flags(&flags, &project));
        }
        argv.extend(["-fsyntax-only", "-fno-diagnostics-color", "-fmax-errors=50", "-iquote"].map(String::from));
        argv.push(dir.display().to_string());
        let mut argv = myde_core::build::with_byte_columns(argv);
        argv.extend(["-x", if cpp { "c++" } else { "c" }, "-"].map(String::from));
        argv
    }

    fn apply_syntax(&mut self, path: &std::path::Path, version: u64, out: &str) {
        // A server may have come up meanwhile: its diagnostics win.
        if !self.lsp.lacks_server(path) {
            return;
        }
        let Some(dv) = self.docs.iter_mut().find(|d| d.doc.path == path) else { return };
        if dv.doc.version() != version {
            return; // stale: the next tick checks the current text
        }
        let rope = dv.doc.rope();
        let shell = dv.doc.lang.id == SHELL;
        let found = if shell { parse_shell(out) } else { parse_gcc(out) };
        let mut diags: Vec<Diag> = found
            .into_iter()
            .filter(|g| g.line < rope.len_lines())
            .map(|g| {
                let from = if shell {
                    // shellcheck counts a tab as 8 columns.
                    let ls = rope.line_to_char(g.line);
                    let (mut col, mut k) = (0, 0);
                    for c in rope.line(g.line).chars().take_while(|c| *c != '\n') {
                        if col >= g.col {
                            break;
                        }
                        col = if c == '\t' { col / 8 * 8 + 8 } else { col + 1 };
                        k += 1;
                    }
                    ls + k
                } else {
                    from_lsp_in(rope, (g.line as u32, g.col as u32), Enc::Utf8)
                };
                let (a, b) = word_at(rope, from);
                let to = if a == from && b > a { b } else { (from + 1).min(rope.len_chars()) };
                Diag { from, to, severity: g.severity, message: g.message, lsp: myde_lsp::serde_json::Value::Null }
            })
            .collect();
        diags.sort_by_key(|d| (d.from, d.severity));
        dv.diags = diags;
    }
}

impl App {
    /// Completion without a server: for C project symbols, library functions, keywords and the
    /// words of open C files; for the other languages (no server installed, e.g. Java on Debian)
    /// keywords and words of open files of the language, on Ctrl+Space only (`explicit`), not
    /// while typing. `word_start` is where the word being typed begins. Names in `taken` (the
    /// templates offered) are left out.
    pub(crate) fn offline_completion(
        &mut self,
        word_start: usize,
        taken: &[CompletionItem],
        explicit: bool,
    ) -> Vec<CompletionItem> {
        let Some(dv) = self.active_doc() else { return Vec::new() };
        let lang = dv.doc.lang;
        // Field values are plain words, as with templates; after `.`/`->` only fields would fit,
        // which the scanner does not know.
        // File names after `#include` are none of these words either.
        let rope = dv.doc.rope();
        let member = crate::completion::after_member_access(rope, word_start)
            || crate::completion::in_include_path(&crate::completion::text_before(rope, word_start));
        let c = lang == Lang::C;
        if member || self.in_template() || (!c && (!explicit || lang.keywords.is_empty())) {
            return Vec::new();
        }
        let item = |label: &str, detail: String, kind: u32, rank: char, call: Option<bool>| CompletionItem {
            label: label.into(),
            detail,
            kind,
            filter: label.into(),
            sort: format!("{rank}{label}"),
            // Calls end up as `name()` with the caret inside, like clangd's.
            text: match call {
                Some(true) => format!("{label}($0)"),
                Some(false) => format!("{label}()"),
                None => label.into(),
            },
            snippet: call == Some(true),
            range: None,
            extra: Vec::new(),
        };
        let mut out: Vec<CompletionItem> = Vec::new();
        let mut seen: std::collections::HashSet<String> = taken.iter().map(|t| t.label.clone()).collect();
        let root = self.root.clone();
        let symbols = if c { self.c_symbols() } else { Vec::new() };
        let library: &[(&str, &str, &str)] = if c { myde_core::libc::FUNCTIONS } else { &[] };
        for (p, s) in symbols {
            if !seen.insert(s.name.clone()) {
                continue;
            }
            let (kind, call) = match s.kind {
                SymKind::Function | SymKind::Prototype => (3, Some(true)),
                SymKind::Type => (22, None),
                SymKind::Macro | SymKind::EnumConst => (21, None),
                SymKind::Global => (6, None),
            };
            let shown = p.strip_prefix(&root).unwrap_or(&p).display().to_string();
            out.push(item(&s.name, format!("{shown}:{}", s.line + 1), kind, '0', call));
        }
        for (name, header, decl) in library {
            if seen.insert(name.to_string()) {
                let args = !myde_core::libc::parameter_ranges(decl).is_empty();
                out.push(item(name, format!("{decl}  <{header}>"), 3, '1', Some(args)));
            }
        }
        for w in lang.keywords.iter().chain(lang.types) {
            if seen.insert(w.to_string()) {
                out.push(item(w, String::new(), 14, '2', None));
            }
        }
        let active = self.active;
        // With several carets the word is typed at each of them.
        let heads: Vec<usize> = self.docs[active].doc.sels().ranges().iter().map(|s| s.head).collect();
        // The scan runs on every typed word start: a file of megabytes (generated tables) would
        // make each such key slow, and its words are no help in completing anyway.
        let small = |d: &&crate::docview::DocView| d.doc.rope().len_chars() <= WORD_SCAN_MAX;
        for (i, d) in self.docs.iter().enumerate().filter(|(_, d)| d.doc.lang == lang && small(d)) {
            let text = d.doc.rope().to_string();
            // Char positions: `words` counts chars too.
            for (at, w) in myde_core::hippie::words(&text) {
                let typed =
                    i == active && (at == word_start || heads.iter().any(|&h| at < h && h <= at + w.chars().count()));
                let plain = w.chars().count() >= 3 && !w.starts_with(|c: char| c.is_ascii_digit());
                if !typed && plain && seen.insert(w.to_string()) {
                    out.push(item(w, String::new(), 1, '3', None));
                }
            }
        }
        out
    }
}

impl App {
    /// Parameter info without a server: the declaration of the call around the caret from the
    /// library table or the project's scanner, the argument being typed marked.
    pub(crate) fn offline_signature(&mut self) -> Option<myde_core::textpos::Signature> {
        let dv = self.active_doc()?;
        if dv.doc.lang != Lang::C {
            return None;
        }
        let (name, arg) = self.open_call()?;
        let label = match self
            .c_symbols()
            .into_iter()
            .find(|(_, s)| s.name == name && matches!(s.kind, SymKind::Function | SymKind::Prototype))
        {
            Some((p, s)) => declaration_at(&p, s.line, &self.docs)?,
            None => myde_core::libc::lookup(&name)?.1.to_string(),
        };
        let params = myde_core::libc::parameter_ranges(&label);
        // Past the last parameter only a `...` takes more.
        let active = params.get(arg).or_else(|| params.last().filter(|_| label.contains("...")));
        Some(myde_core::textpos::Signature { active: active.copied(), label })
    }
}

/// `int f(int a, char *b)` from the declaration starting on `line` of `path` (open text first),
/// joined when it spans lines.
fn declaration_at(path: &std::path::Path, line: usize, docs: &[crate::docview::DocView]) -> Option<String> {
    let text = match docs.iter().find(|d| d.doc.path == path) {
        Some(d) => d.doc.rope().to_string(),
        None => std::fs::read_to_string(path).ok()?,
    };
    let mut decl = String::new();
    let mut depth = 0i32;
    for l in text.lines().skip(line).take(8) {
        for c in l.chars() {
            decl.push(c);
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(decl.split_whitespace().collect::<Vec<_>>().join(" "));
                    }
                }
                _ => {}
            }
        }
        decl.push(' ');
    }
    None
}

#[derive(Debug, PartialEq)]
struct GccDiag {
    /// 0-based line, 0-based byte column.
    line: usize,
    col: usize,
    severity: u8,
    message: String,
}

/// Errors and warnings gcc reports for its standard input (`<stdin>:3:5: error: …`); notes and
/// problems inside included files are left out.
fn parse_gcc(out: &str) -> Vec<GccDiag> {
    out.lines()
        .filter_map(|l| {
            let mut parts = l.strip_prefix("<stdin>:")?.splitn(3, ':');
            let line: usize = parts.next()?.parse().ok()?;
            let col: usize = parts.next()?.parse().ok()?;
            let rest = parts.next()?.trim_start();
            let (severity, message) = [("error: ", 1), ("fatal error: ", 1), ("warning: ", 2)]
                .iter()
                .find_map(|(p, s)| rest.strip_prefix(p).map(|m| (*s, m)))?;
            // Headers are checked as main files (`-x c-header` does not read stdin).
            if message.contains("pragma once") && message.contains("in main file") {
                return None;
            }
            Some(GccDiag { line: line.checked_sub(1)?, col: col.saturating_sub(1), severity, message: message.into() })
        })
        .collect()
}

/// shellcheck in gcc format (`-:3:5: error: msg [SC1072]`, notes as hints) or a shell's `-n`
/// check (`bash: line 3: syntax error near unexpected token `fi'`, also `sh: 3: …` from dash).
fn parse_shell(out: &str) -> Vec<GccDiag> {
    out.lines()
        .filter_map(|l| {
            if let Some(rest) = l.strip_prefix("-:") {
                let mut parts = rest.splitn(3, ':');
                let line: usize = parts.next()?.parse().ok()?;
                let col: usize = parts.next()?.parse().ok()?;
                let rest = parts.next()?.trim_start();
                let (severity, message) = [("error: ", 1), ("warning: ", 2), ("note: ", 3)]
                    .iter()
                    .find_map(|(p, s)| rest.strip_prefix(p).map(|m| (*s, m)))?;
                return Some(GccDiag {
                    line: line.checked_sub(1)?,
                    col: col.saturating_sub(1),
                    severity,
                    message: message.into(),
                });
            }
            // bash: "bash: line 3: msg"; dash: "sh: 3: msg".
            let rest = l.split_once(": ")?.1;
            let rest = rest.strip_prefix("line ").unwrap_or(rest);
            let (n, message) = rest.split_once(": ")?;
            let line: usize = n.trim().parse().ok()?;
            Some(GccDiag { line: line.checked_sub(1)?, col: 0, severity: 1, message: message.trim().into() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_checks_become_diagnostics() {
        let sc = "-:2:1: error: Did you forget the 'then' for this 'if'? [SC1049]\n\
            -:1:6: warning: a is referenced but not assigned. [SC2154]\n\
            -:1:6: note: Double quote to prevent globbing and word splitting. [SC2086]\n";
        let g = parse_shell(sc);
        assert_eq!(g.len(), 3);
        assert_eq!((g[0].line, g[0].col, g[0].severity), (1, 0, 1));
        assert_eq!((g[1].line, g[1].col, g[1].severity), (0, 5, 2));
        assert_eq!(g[2].severity, 3);
        let bash = parse_shell("bash: line 5: syntax error: unexpected end of file\n");
        assert_eq!((bash[0].line, bash[0].message.as_str()), (4, "syntax error: unexpected end of file"));
        let dash = parse_shell("sh: 3: Syntax error: \"fi\" unexpected\n");
        assert_eq!(dash[0].line, 2);
        assert_eq!(shell_dialect("#!/bin/sh\n"), "sh");
        assert_eq!(shell_dialect("#!/usr/bin/env bash\n"), "bash");
        assert_eq!(shell_dialect("echo\n"), "bash");
    }

    #[test]
    fn gcc_output_becomes_diagnostics() {
        let out = "<stdin>: In function 'main':\n\
            <stdin>:9:9: error: 'x' undeclared (first use in this function)\n\
            <stdin>:9:9: note: each undeclared identifier is reported only once\n\
            <stdin>:4:12: warning: unused variable 'y' [-Wunused-variable]\n\
            In file included from <stdin>:2:\n\
            ./helfer.h:1:1: error: unknown type name 'intt'\n\
            <stdin>:1:10: fatal error: nix.h: No such file or directory\n\
            <stdin>:1:9: warning: #pragma once in main file\n";
        let g = parse_gcc(out);
        assert_eq!(
            g,
            [
                GccDiag { line: 8, col: 8, severity: 1, message: "'x' undeclared (first use in this function)".into() },
                GccDiag { line: 3, col: 11, severity: 2, message: "unused variable 'y' [-Wunused-variable]".into() },
                GccDiag { line: 0, col: 9, severity: 1, message: "nix.h: No such file or directory".into() },
            ]
        );
    }

    #[test]
    fn include_names() {
        assert_eq!(included("#include \"a/b.h\"\n"), Some("a/b.h"));
        assert_eq!(included("  #  include \"x.h\" // c"), Some("x.h"));
        assert_eq!(included("#include <stdio.h>"), None);
        assert_eq!(included("int x;"), None);
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;
    use crate::app::{App, Options};
    use proptest::prelude::*;

    /// A C file and a shell script open, no language server.
    fn app(name: &str) -> (std::path::PathBuf, App) {
        let d = std::env::temp_dir().join(format!("myde-qa-offline-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("config")).unwrap();
        std::fs::write(d.join("config/config.toml"), "[lsp]\ncommand = []\n").unwrap();
        std::fs::write(d.join("a.c"), "int x;\n\tint y; // ä\n").unwrap();
        std::fs::write(d.join("s.sh"), "#!/bin/sh\n\tif x\n").unwrap();
        let a = App::new(Options {
            files: vec![d.join("a.c"), d.join("s.sh")],
            state_dir: d.join("state"),
            config_dir: d.join("config"),
            system_clipboard: false,
        });
        (d, a)
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Output of any gcc, shellcheck or shell (other versions, other languages, garbage):
        /// the places land inside the checked text.
        #[test]
        fn checker_output_of_any_text(lines in prop::collection::vec(
            (prop::sample::select(vec!["<stdin>:", "-:", "bash: line ", "sh: ", "x: "]),
             prop::sample::select(vec!["0", "1", "2", "3", "99999999999999999999", "18446744073709551615", "-1", ""]),
             prop::sample::select(vec![":", ": "]),
             prop::sample::select(vec!["0", "1", "5", "100000", "18446744073709551615", ""]),
             prop::sample::select(vec![": error: e", ": warning: w", ": note: n", ": fatal error: f", ": x", ""])),
            0..8)) {
            let out: String = lines.iter().map(|(a, b, c, d, e)| format!("{a}{b}{c}{d}{e}\n")).collect();
            let _ = parse_gcc(&out);
            let _ = parse_shell(&out);
            let (d, mut a) = app("any");
            for i in 0..a.docs.len() {
                let (path, version) = (a.docs[i].doc.path.clone(), a.docs[i].doc.version());
                a.apply_syntax(&path, version, &out);
                let len = a.docs[i].doc.rope().len_chars();
                prop_assert!(a.docs[i].diags.iter().all(|g| g.from <= g.to && g.to <= len), "{:?}", a.docs[i].diags);
            }
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// Columns past the line end (tabs, other compilers) stay on their line.
    #[test]
    fn places_past_the_line_end_stay_on_the_line() {
        let (d, mut a) = app("past");
        let (path, version) = (a.docs[0].doc.path.clone(), a.docs[0].doc.version());
        a.apply_syntax(&path, version, "<stdin>:2:100000: error: e\n<stdin>:9:1: error: gone\n");
        let rope = a.docs[0].doc.rope();
        let diags: Vec<(usize, usize)> = a.docs[0].diags.iter().map(|g| (g.from, g.to)).collect();
        // Line 2 is "\tint y; // ä" (chars 7..20); the place clamps to its end.
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert_eq!(rope.char_to_line(diags[0].0), 1, "{diags:?}");
        let (path, version) = (a.docs[1].doc.path.clone(), a.docs[1].doc.version());
        a.apply_syntax(&path, version, "-:2:100: error: e [SC1]\nsh: 2: Syntax error\n");
        assert_eq!(a.docs[1].diags.len(), 2);
        assert!(a.docs[1].diags.iter().all(|g| a.docs[1].doc.rope().char_to_line(g.from) == 1));
        let _ = std::fs::remove_dir_all(d);
    }

    /// shellcheck prints its findings on stdout, gcc and `bash -n` on stderr: both must arrive.
    #[test]
    fn check_output_collects_stdout_and_stderr() {
        let dir = std::env::temp_dir();
        let argv: Vec<String> =
            ["sh", "-c", "cat >/dev/null; echo '-:1:1: error: aus stdout [SC1]'; echo 'sh: 2: aus stderr' >&2"]
                .map(String::from)
                .to_vec();
        let out = check_output(&argv, &dir, "echo hallo\n".into()).expect("sh starts");
        assert!(out.contains("aus stdout") && out.contains("aus stderr"), "{out:?}");
        let g = parse_shell(&out);
        assert_eq!(g.len(), 2, "{g:?}");
        assert!(check_output(&["myde-gibt-es-nicht".to_string()], &dir, String::new()).is_none());
        assert!(check_output(&[], &dir, String::new()).is_none());
    }
}
