//! `myde --check`: what works on this computer and what is missing (Spec 7.4).
//! Every point prints ✓, ⚠ or ✗; problems name the effect on myDE and the apt package.

use crate::config::Config;
use crate::features::{self, Feature, State};
#[cfg(feature = "format")]
use crate::format;
use myde_core::paths::{self, StateDir};
use std::fs::File;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const LIMIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub level: Level,
    pub name: &'static str,
    pub result: String,
    /// What it means for myDE and how to fix it; empty when all is well.
    pub effect: String,
}

impl Item {
    pub fn ok(name: &'static str, result: impl Into<String>) -> Item {
        Item { level: Level::Ok, name, result: result.into(), effect: String::new() }
    }
    pub fn warn(name: &'static str, result: impl Into<String>, effect: impl Into<String>) -> Item {
        Item { level: Level::Warn, name, result: result.into(), effect: effect.into() }
    }
    pub fn fail(name: &'static str, result: impl Into<String>, effect: impl Into<String>) -> Item {
        Item { level: Level::Fail, name, result: result.into(), effect: effect.into() }
    }
}

pub fn summary(items: &[Item]) -> String {
    let count = |l: Level| items.iter().filter(|i| i.level == l).count();
    let (fail, warn) = (count(Level::Fail), count(Level::Warn));
    let mut parts = Vec::new();
    if fail > 0 {
        parts.push(format!("{fail} {}", if fail == 1 { "Problem" } else { "Probleme" }));
    }
    if warn > 0 {
        parts.push(format!("{warn} {}", if warn == 1 { "Warnung" } else { "Warnungen" }));
    }
    if parts.is_empty() { "Alles bereit.".into() } else { parts.join(", ") + "." }
}

pub fn render(items: &[Item], color: bool) -> String {
    let mut out = String::new();
    for i in items {
        let (mark, code) = match i.level {
            Level::Ok => ("✓", "32"),
            Level::Warn => ("⚠", "33"),
            Level::Fail => ("✗", "31"),
        };
        let mark = if color { format!("\x1b[{code}m{mark}\x1b[0m") } else { mark.to_string() };
        // At least one space, also after names longer than the column.
        out += &format!("{mark} {:<17} {}\n", i.name, i.result);
        if !i.effect.is_empty() {
            out += &format!("  → {}\n", i.effect);
        }
    }
    out += &summary(items);
    out += "\n";
    let pkgs = missing_packages(items);
    if !pkgs.is_empty() {
        out += &format!("Fehlende Pakete auf einmal: sudo apt install {}\n", pkgs.join(" "));
    }
    out
}

#[derive(Debug)]
pub enum RunError {
    NotFound,
    Timeout,
    Other(String),
}

pub struct Ran {
    pub status: ExitStatus,
    /// stdout and stderr together.
    pub out: String,
}

/// Runs `cmd` in `dir` with stdin closed; kills it after `limit`.
pub fn run(cmd: &mut Command, dir: &Path, limit: Duration) -> Result<Ran, RunError> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let log = dir.join(format!("out-{}.txt", N.fetch_add(1, Ordering::Relaxed)));
    let file = File::create(&log).map_err(|e| RunError::Other(e.to_string()))?;
    let err = file.try_clone().map_err(|e| RunError::Other(e.to_string()))?;
    let mut child = match cmd.current_dir(dir).stdin(Stdio::null()).stdout(file).stderr(err).spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(RunError::NotFound),
        Err(e) => return Err(RunError::Other(e.to_string())),
    };
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Timeout);
            }
        }
    };
    let out = String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()).into_owned();
    Ok(Ran { status, out })
}

fn first_line(s: &str) -> String {
    s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string()
}

/// Result text for a program that could not run.
fn problem(e: &RunError) -> String {
    match e {
        RunError::NotFound => "nicht gefunden".into(),
        RunError::Timeout => "antwortet nicht".into(),
        RunError::Other(m) => m.clone(),
    }
}

pub fn utf8_locale(values: [Option<String>; 3]) -> bool {
    values
        .into_iter()
        .flatten()
        .find(|v| !v.is_empty())
        .is_some_and(|v| v.to_ascii_lowercase().replace('-', "").contains("utf8"))
}

const HELLO: &str = "#include <stdio.h>\nint main(void) {\n    printf(\"hallo\\n\");\n    return 0;\n}\n";
const OVERFLOW: &str = "#include <stdlib.h>\nint main(void) {\n    char *p = malloc(4);\n    volatile int i = 4;\n    p[i] = 1;\n    free(p);\n    return 0;\n}\n";

/// Builds `src` as `exe` with `flags` and runs it.
fn build_and_run(
    cc: &str,
    flags: &[String],
    ldflags: &[String],
    src: &str,
    exe: &str,
    dir: &Path,
) -> Result<Ran, String> {
    let c = format!("{exe}.c");
    std::fs::write(dir.join(&c), src).map_err(|e| e.to_string())?;
    let built = run(Command::new(cc).args(flags).arg(&c).arg("-o").arg(exe).args(ldflags), dir, LIMIT)
        .map_err(|e| problem(&e))?;
    if !built.status.success() {
        return Err(format!("Bauen gescheitert: {}", first_line(&built.out)));
    }
    run(&mut Command::new(dir.join(exe)), dir, LIMIT).map_err(|e| problem(&e))
}

fn gcc(cfg: &Config, dir: &Path) -> Item {
    let cc = cfg.build.cc.as_str();
    let effect = if cc == "gcc" {
        "kein Bauen und Ausführen (apt: gcc)".to_string()
    } else {
        format!("kein Bauen und Ausführen ([build] cc = {cc:?})")
    };
    let version = match run(Command::new(cc).arg("--version"), dir, LIMIT) {
        Ok(r) => first_line(&r.out),
        Err(e) => return Item::fail("gcc", problem(&e), effect),
    };
    match build_and_run(cc, &[], &[], HELLO, "hallo", dir) {
        Ok(r) if r.status.success() && r.out.contains("hallo") => Item::ok("gcc", version),
        Ok(r) => Item::fail("gcc", format!("Testprogramm endet mit {}", r.status), effect),
        Err(m) => Item::fail("gcc", m, effect),
    }
}

fn build_flags(cfg: &Config, dir: &Path) -> Item {
    let b = &cfg.build;
    let effect = "Programme stürzen ab oder Fehler bleiben unbemerkt – `-fsanitize=…` aus `cflags` in config/config.toml entfernen";
    match build_and_run(&b.cc, &b.cflags, &b.ldflags, HELLO, "hallo_flags", dir) {
        Ok(r) if r.status.success() => {}
        Ok(r) => {
            return Item::fail(
                "Bau-Einstellungen",
                format!("Testprogramm endet mit {}: {}", r.status, first_line(&r.out)),
                effect,
            );
        }
        Err(m) => return Item::fail("Bau-Einstellungen", m, effect),
    }
    if !b.cflags.iter().any(|f| f.starts_with("-fsanitize=") && f.contains("address")) {
        return Item::ok("Bau-Einstellungen", "ohne Speicherprüfung");
    }
    match build_and_run(&b.cc, &b.cflags, &b.ldflags, OVERFLOW, "ueberlauf", dir) {
        Ok(r) if r.out.contains("AddressSanitizer") => Item::ok("Bau-Einstellungen", "Speicherprüfung aktiv"),
        Ok(_) => Item::fail("Bau-Einstellungen", "Speicherprüfung meldet keinen Fehler", effect),
        Err(m) => Item::fail("Bau-Einstellungen", m, effect),
    }
}

/// `-m32` (32-bit programs in old exams) needs gcc-multilib: builds a small program with it in a
/// folder of its own that goes away again.
#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn m32(cfg: &Config, dir: &Path) -> Item {
    let sub = dir.join("m32");
    let built = std::fs::create_dir(&sub).map_err(|e| e.to_string()).and_then(|()| {
        std::fs::write(sub.join("m32.c"), HELLO).map_err(|e| e.to_string())?;
        let r = run(Command::new(&cfg.build.cc).args(["-m32", "m32.c", "-o", "m32"]), &sub, LIMIT)
            .map_err(|e| problem(&e))?;
        // gcc starts with "In file included from …": the error line says what is missing.
        let error = r.out.lines().find(|l| l.contains("error")).map_or_else(|| first_line(&r.out), str::to_string);
        if r.status.success() { Ok(()) } else { Err(format!("Bauen gescheitert: {}", error.trim())) }
    });
    let _ = std::fs::remove_dir_all(&sub);
    m32_item(built)
}

#[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
fn m32_item(built: Result<(), String>) -> Item {
    match built {
        Ok(()) => Item::ok("gcc -m32", "32-Bit-Programme lassen sich bauen"),
        Err(m) => Item::warn("gcc -m32", m, "-m32 (32-Bit-Programme) geht nicht, nur 64 Bit (apt: gcc-multilib)"),
    }
}

/// `exe --version` → ✓ with its first line, else ⚠ with `effect`.
fn version(name: &'static str, exe: &str, effect: &str, dir: &Path) -> Item {
    // gopls only knows the subcommand and calls --version an error.
    let gopls = Path::new(exe).file_name().is_some_and(|n| n == "gopls");
    version_with(name, exe, if gopls { "version" } else { "--version" }, effect, dir)
}

/// `exe flag` → ✓ with its first line, else ⚠ with `effect`.
fn version_with(name: &'static str, exe: &str, flag: &str, effect: &str, dir: &Path) -> Item {
    match run(Command::new(myde_core::paths::program(exe)).arg(flag), dir, LIMIT) {
        Ok(r) if r.status.success() => Item::ok(name, first_line(&r.out)),
        // In PATH only as a link to rustup: the component is missing.
        Ok(r) if paths::rustup_missing(&r.out) => {
            Item::warn(name, "nur der rustup-Platzhalter", format!("{effect} (rustup component add {exe})"))
        }
        Ok(r) => Item::warn(name, format!("gescheitert: {}", first_line(&r.out)), effect),
        Err(e) => Item::warn(name, problem(&e), effect),
    }
}

/// The debugger's gdb: ✓ from version 14 (DAP), else ⚠ – it never stops myDE from working.
#[cfg(feature = "debugger")]
pub fn gdb_item(version: Result<String, String>) -> Item {
    const EFFECT: &str = "Debugger (Shift+F9) geht nicht – Haltepunkte, Bauen und Starten schon";
    match version {
        Ok(v) => match crate::debug::gdb_major(&v) {
            Some(m) if m >= crate::debug::GDB_DAP => Item::ok("gdb", first_line(&v)),
            _ => Item::warn("gdb", first_line(&v), format!("{EFFECT} (braucht gdb ≥ {})", crate::debug::GDB_DAP)),
        },
        Err(e) => Item::warn("gdb", e, format!("{EFFECT} (apt: gdb)")),
    }
}

/// The gdb of `[debugger] command` (its arguments before `--version`); another program than plain
/// gdb is named in the result.
#[cfg(feature = "debugger")]
fn gdb(cfg: &Config, dir: &Path) -> Item {
    let command = crate::debug::gdb_command(&cfg.debugger.command);
    let own = command[0] != "gdb";
    let named = |s: String| if own { format!("{}: {s}", command[0]) } else { s };
    let mut item = gdb_item(match run(Command::new(&command[0]).args(&command[1..]).arg("--version"), dir, LIMIT) {
        Ok(r) if r.status.success() => Ok(r.out),
        Ok(r) => Err(named(format!("gescheitert: {}", first_line(&r.out)))),
        Err(e) => Err(named(problem(&e))),
    });
    // Not apt's gdb: the "Fehlende Pakete" line must not offer it.
    if own {
        item.effect = item.effect.replace("(apt: gdb)", "([debugger] command in config.toml)");
    }
    item
}

#[cfg(feature = "format")]
fn clang_format(cfg: &Config, dir: &Path) -> Item {
    let effect = "kein Ctrl+Alt+L (apt: clang-format)";
    let file = dir.join("format.c");
    let style = format::style_arg(&file, &cfg.format.style, &cfg.settings());
    match format::run(&cfg.format.command, &style, &file, "int  x;\n", None) {
        Ok(repls) => {
            // Applied as the editor does: an answer that does not fit the text is no panic.
            let rope = myde_core::Rope::from_str("int  x;\n");
            let Some(changes) = format::replacement_changes(&rope, repls) else {
                return Item::warn("clang-format", "Antwort passt nicht zum Text", effect);
            };
            let mut out = rope.clone();
            myde_core::Transaction::new(&rope, changes).apply(&mut out);
            let text = out.to_string();
            if text == "int x;\n" {
                let exe = cfg.format.command.first().map_or("clang-format", String::as_str);
                version("clang-format", exe, effect, dir)
            } else {
                Item::warn("clang-format", format!("formatiert unerwartet: {text:?}"), effect)
            }
        }
        Err(m) => Item::warn("clang-format", m, effect),
    }
}

fn man_pages(cfg: &Config, dir: &Path) -> Item {
    let Some(argv) = cfg.doc.man_program() else {
        return Item::ok("man-Seiten", "abgeschaltet ([doc] man_command = [])");
    };
    let effect = "Ctrl+Q ohne man-Seiten (apt: manpages-dev)";
    // printf(3) for the C library, read(2) for system calls: both come with manpages-dev.
    let mut found = Vec::new();
    for (section, page) in [("3", "printf"), ("2", "read")] {
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]).args(["-w", section, page]);
        match run(&mut cmd, dir, LIMIT) {
            Ok(r) if r.status.success() => found.push(first_line(&r.out)),
            Ok(_) => return Item::warn("man-Seiten", format!("{page}({section}) fehlt"), effect),
            Err(e) => {
                return Item::warn(
                    "man-Seiten",
                    format!("{} {}", argv[0], problem(&e)),
                    "Ctrl+Q ohne man-Seiten (apt: man-db manpages-dev)",
                );
            }
        }
    }
    Item::ok("man-Seiten", found.first().cloned().unwrap_or_default())
}

/// Copying to other programs needs wl-copy/xclip/xsel in a desktop session (OSC 52 is not enough
/// in VTE terminals); `has` says whether a program is on `$PATH`.
pub fn clipboard_item(wayland: bool, x11: bool, has: impl Fn(&str) -> bool) -> Item {
    const NAME: &str = "Zwischenablage";
    if !wayland && !x11 {
        return Item::ok(NAME, "nicht geprüft (keine Desktop-Sitzung)");
    }
    let tools: Vec<&str> = crate::clipboard::tools_for(true, wayland, x11).into_iter().map(|(t, _)| t).collect();
    match tools.iter().find(|t| has(t)) {
        Some(t) => Item::ok(NAME, *t),
        None => Item::warn(
            NAME,
            format!("{} nicht gefunden", tools.join(", ")),
            format!(
                "Kopieren in andere Programme (Browser, Abgabe) geht nicht (apt: {})",
                if x11 { "xclip" } else { "wl-clipboard" }
            ),
        ),
    }
}

fn clipboard(cfg: &Config) -> Item {
    // `[clipboard] copy` is tried first; the built-in tools stay the fallback.
    if let Some(own) = cfg.clipboard.copy.first().filter(|p| !p.is_empty()) {
        return match paths::on_path(own) {
            true => Item::ok("Zwischenablage", format!("{own} ([clipboard] copy)")),
            false => Item::warn(
                "Zwischenablage",
                format!("{own} ([clipboard] copy) nicht gefunden"),
                "es gelten wl-copy, xclip, xsel bzw. OSC 52",
            ),
        };
    }
    let path: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let has = |t: &str| path.iter().any(|d| d.join(t).is_file());
    clipboard_item(std::env::var_os("WAYLAND_DISPLAY").is_some(), std::env::var_os("DISPLAY").is_some(), has)
}

fn utf8() -> Item {
    let v = |k: &str| std::env::var(k).ok();
    if utf8_locale([v("LC_ALL"), v("LC_CTYPE"), v("LANG")]) {
        Item::ok("UTF-8", v("LC_ALL").or(v("LC_CTYPE")).or(v("LANG")).unwrap_or_default())
    } else {
        Item::warn(
            "UTF-8",
            "keine UTF-8-Sprache eingestellt",
            "Umlaute und Sonderzeichen werden evtl. falsch dargestellt",
        )
    }
}

fn backups() -> Item {
    match paths::state_choice() {
        StateDir::Home(p) => Item::ok("Sicherungen", p.display().to_string()),
        StateDir::Beside(p) => Item::warn(
            "Sicherungen",
            p.display().to_string(),
            "der übliche Ordner ist nicht beschreibbar – Sicherungen liegen neben dem Programm",
        ),
        StateDir::Unwritable(p) => Item::fail(
            "Sicherungen",
            format!("{} nicht beschreibbar", p.display()),
            "keine Sicherungen bei Absturz; auch state/ neben dem Programm ist nicht nutzbar",
        ),
    }
}

fn settings(config_dir: &Path) -> Item {
    let (cfg_err, no_effect) = match Config::read(config_dir) {
        Ok((_, problem)) => (None, problem),
        Err(e) => (Some(e), None),
    };
    let (_, km_err) = myde_keymap::Keymap::load_file(&config_dir.join("keymap.xml"));
    let (_, tpl_err) = crate::templates::Templates::load(config_dir);
    let (_, glossary_err) = crate::glossary::load(config_dir);
    let ignored = std::env::var_os("MYDE_CONFIG_DIR").is_none().then(paths::exe_dir).flatten();
    // Every file's problem, not only the first one's: each is fixed in its own file.
    let effect = if no_effect.is_some() { "wirkt nicht; alle anderen Einstellungen gelten" } else { "" };
    let (mut fails, mut warns): (Vec<String>, Vec<String>) =
        (cfg_err.into_iter().collect(), no_effect.into_iter().collect());
    for e in [km_err, tpl_err, glossary_err].into_iter().flatten() {
        if e.ends_with(myde_keymap::PARTIAL) { warns.push(e) } else { fails.push(e) }
    }
    if !fails.is_empty() {
        fails.extend(warns);
        return Item::fail("Einstellungen", fails.join("; "), format!("Standardwerte statt {}", config_dir.display()));
    }
    if !warns.is_empty() {
        return Item::warn("Einstellungen", warns.join("; "), effect);
    }
    match paths::ignored_bundled_config(ignored.as_deref()) {
        Some(bad) => Item::warn(
            "Einstellungen",
            format!("{} wird ignoriert: für andere beschreibbar oder ein Symlink", bad.display()),
            format!(
                "es gelten {}; beheben: chmod -R go-w '{}'",
                config_dir.display(),
                bad.parent().unwrap_or(&bad).display()
            ),
        ),
        None => Item::ok("Einstellungen", config_dir.display().to_string()),
    }
}

pub const CLANGD_LIMIT: Duration = Duration::from_secs(20);

/// Real completion on a tiny project: `p.` must offer the fields `x` and `y`.
#[cfg(feature = "lsp")]
pub fn clangd(cfg: &Config, dir: &Path, limit: Duration) -> Item {
    use myde_lsp::protocol::{initialize_params, parse_completion, path_to_uri};
    use myde_lsp::serde_json::json;
    use myde_lsp::{LspClient, LspEvent};
    let effect = "nur einfache Completion, Fehler über gcc, Ctrl+B über eigene Suche; kein Umbenennen, keine Find Usages (apt: clangd)";
    let Some(exe) = cfg.lsp.command.first() else {
        return Item::warn(
            "clangd",
            "abgeschaltet ([lsp] command = [])",
            "nur einfache Completion, Fehler über gcc, Ctrl+B über eigene Suche",
        );
    };
    let project = dir.join("clangd");
    let src = "struct punkt { int x; int y; };\nint main(void) {\n    struct punkt p;\n    p.\n    return 0;\n}\n";
    let file = project.join("main.c");
    if let Err(e) = std::fs::create_dir_all(&project).and_then(|()| std::fs::write(&file, src)) {
        return Item::fail("clangd", e.to_string(), effect);
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut client = match LspClient::spawn(&cfg.lsp.command, &project, move |e| {
        let _ = tx.send(e);
    }) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Item::fail("clangd", "nicht gefunden", effect),
        Err(e) => return Item::fail("clangd", e.to_string(), effect),
    };
    let end = Instant::now() + limit;
    // Waits for the first event matching `pred`; None on timeout or when the server ended.
    let wait = |pred: &dyn Fn(&LspEvent) -> bool| -> Option<LspEvent> {
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left.min(Duration::from_millis(200))) {
                Ok(LspEvent::Exited) => return None,
                Ok(e) if pred(&e) => return Some(e),
                _ => {}
            }
        }
        None
    };
    let init = client.request("initialize", initialize_params(&project));
    if wait(&|e| matches!(e, LspEvent::Response { id, .. } if *id == init)).is_none() {
        return Item::fail("clangd", if client.is_alive() { "antwortet nicht" } else { "beendet sich sofort" }, effect);
    }
    client.notify("initialized", json!({}));
    let uri = path_to_uri(&file);
    client.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "c", "version": 1, "text": src}}),
    );
    let id = client.request(
        "textDocument/completion",
        json!({"textDocument": {"uri": uri}, "position": {"line": 3, "character": 6},
               "context": {"triggerKind": 2, "triggerCharacter": "."}}),
    );
    let Some(LspEvent::Response { result: Ok(v), .. }) =
        wait(&|e| matches!(e, LspEvent::Response { id: i, .. } if *i == id))
    else {
        return Item::fail("clangd", "antwortet nicht auf Completion", effect);
    };
    let labels: Vec<String> = parse_completion(&v).0.into_iter().map(|c| c.label.trim().to_string()).collect();
    if !["x", "y"].iter().all(|f| labels.iter().any(|l| l == f)) {
        return Item::fail("clangd", format!("Completion ohne Felder x, y: {labels:?}"), effect);
    }
    drop(client);
    match run(Command::new(myde_core::paths::program(exe)).arg("--version"), dir, LIMIT) {
        Ok(r) => Item::ok("clangd", first_line(&r.out)),
        Err(_) => Item::ok("clangd", "Completion funktioniert"),
    }
}

/// What the terminal answered to XTVERSION, the kitty keyboard query and DA1.
#[derive(Debug, Default, PartialEq)]
pub struct Replies {
    pub name: Option<String>,
    pub kitty_keys: bool,
    /// DA1 arrived; it is answered last, so nothing else is coming.
    pub complete: bool,
}

pub fn parse_replies(bytes: &[u8]) -> Replies {
    let s = String::from_utf8_lossy(bytes);
    let mut r = Replies::default();
    if let Some(start) = s.find("\x1bP>|") {
        let rest = &s[start + 4..];
        r.name = rest.find("\x1b\\").map(|end| rest[..end].to_string());
    }
    let csi_q: Vec<&str> = s.split("\x1b[?").skip(1).collect();
    r.kitty_keys = csi_q.iter().any(|t| t.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with('u'));
    r.complete = csi_q.iter().any(|t| t.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';').starts_with('c'));
    r
}

pub fn terminal_item(replies: Option<Replies>, term: Option<String>, colorterm: Option<String>) -> Item {
    let Some(r) = replies else {
        return Item::warn("Terminal", "nicht geprüft (kein Terminal)", "");
    };
    let term = term.unwrap_or_else(|| "?".into());
    let name = match (&r.name, r.complete) {
        (Some(n), _) => n.clone(),
        (None, true) => "unbekannt".into(),
        (None, false) => "antwortet nicht".into(),
    };
    let mut effects = Vec::new();
    if !r.kitty_keys {
        effects.push(
            "Ctrl+Shift-Tasten und doppeltes Shift fehlen – myDE nimmt Alt+Shift (Anleitung „Terminal ohne kitty“)",
        );
    }
    if !matches!(colorterm.as_deref(), Some("truecolor" | "24bit")) {
        effects.push("Farben vereinfacht");
    }
    let result = format!("{name}, TERM={term}");
    if effects.is_empty() { Item::ok("Terminal", result) } else { Item::warn("Terminal", result, effects.join("; ")) }
}

/// Raw mode on the terminal; restored when dropped, also on early return.
struct RawTty {
    fd: std::os::fd::RawFd,
    saved: libc::termios,
}

impl Drop for RawTty {
    fn drop(&mut self) {
        // SAFETY: fd is the open /dev/tty, saved came from tcgetattr on it.
        unsafe { libc::tcsetattr(self.fd, libc::TCSANOW, &self.saved) };
    }
}

/// Asks the controlling terminal (also when stdout is a pipe); None without one.
fn query_tty() -> Option<Replies> {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let mut tty =
        std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY).open("/dev/tty").ok()?;
    let fd = tty.as_raw_fd();
    // SAFETY: plain termios calls on an open descriptor with valid pointers.
    let _raw = unsafe {
        let mut saved: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut saved) != 0 {
            return None;
        }
        let mut raw = saved;
        libc::cfmakeraw(&mut raw);
        libc::tcsetattr(fd, libc::TCSANOW, &raw);
        RawTty { fd, saved }
    };
    tty.write_all(b"\x1b[>q\x1b[?u\x1b[c").ok()?;
    let end = Instant::now() + Duration::from_secs(1);
    let mut got = Vec::new();
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd.
        if unsafe { libc::poll(&mut p, 1, left.as_millis().max(1) as i32) } <= 0 {
            break;
        }
        let mut buf = [0u8; 256];
        match tty.read(&mut buf) {
            Ok(n) if n > 0 => got.extend_from_slice(&buf[..n]),
            _ => break,
        }
        if parse_replies(&got).complete {
            break;
        }
    }
    Some(parse_replies(&got))
}

#[cfg(feature = "notes")]
fn notes(config_dir: &Path) -> Item {
    let n = crate::notes::load_notes(config_dir, None);
    let (folder, embedded) = (n.folder_count(), n.embedded_count());
    if folder + embedded == 0 {
        return Item::ok("Notizen", "keine");
    }
    Item::ok("Notizen", format!("{folder} Dateien in {}, {embedded} eingebettet", n.dir.display()))
}

/// PDF text and viewer as set in `[notes]`; an empty command is switched off.
#[cfg(feature = "media")]
fn notes_tools(cfg: &Config, dir: &Path) -> Vec<Item> {
    let pdf = match cfg.notes.pdf_text.first() {
        None => Item::ok("pdftotext", "abgeschaltet ([notes] pdf_text = [])"),
        Some(exe) => {
            let fix = if exe == "pdftotext" { "apt: poppler-utils" } else { "Einstellung [notes] pdf_text" };
            version_with("pdftotext", exe, "-v", &format!("PDFs ohne vorbereiteten Text nicht lesbar ({fix})"), dir)
        }
    };
    let viewer = match cfg.notes.viewer.first() {
        None => Item::ok("Betrachter", "abgeschaltet ([notes] viewer = [])"),
        Some(exe) => {
            let fix = if exe == "xdg-open" { "apt: xdg-utils" } else { "Einstellung [notes] viewer" };
            version("Betrachter", exe, &format!("PDFs und Bilder nicht extern zu öffnen ({fix})"), dir)
        }
    };
    vec![pdf, viewer]
}

/// Features that are off or left out (Spec 11.1): a note, never a problem.
fn features_item(cfg: &Config) -> Item {
    let (mut off, mut missing) = (Vec::new(), Vec::new());
    for f in Feature::ALL {
        match features::state(*f, cfg) {
            State::On => {}
            State::NotBuilt => missing.push(f.name()),
            State::Disabled | State::Needs(_) => off.push(f.name()),
        }
    }
    let mut parts = Vec::new();
    if !off.is_empty() {
        parts.push(format!("aus: {}", off.join(", ")));
    }
    if !missing.is_empty() {
        parts.push(format!("nicht enthalten: {}", missing.join(", ")));
    }
    let result = if parts.is_empty() { "alle eingebaut und eingeschaltet".to_string() } else { parts.join("; ") };
    Item::ok("Funktionen", format!("{result} (myde --features)"))
}

/// Compilers and interpreters of the built-in languages besides C (Shift+F10, Spec 11.2).
// Which pushes exist depends on the built-in languages.
#[allow(unused_mut, unused_variables, clippy::vec_init_then_push)]
fn language_tools(cfg: &Config, dir: &Path) -> Vec<Item> {
    let mut items = Vec::new();
    #[cfg(feature = "lang-cpp")]
    items.push(version("g++", &cfg.build.cxx, "C++-Dateien lassen sich nicht bauen (apt: g++)", dir));
    #[cfg(feature = "lang-rust")]
    items.push(version("cargo", "cargo", "Rust lässt sich nicht bauen (apt: cargo)", dir));
    #[cfg(feature = "lang-python")]
    items.push(version("python3", "python3", "Python-Dateien lassen sich nicht ausführen (apt: python3)", dir));
    #[cfg(feature = "lang-go")]
    items.push(version_with("go", "go", "version", "Go-Dateien lassen sich nicht ausführen (apt: golang-go)", dir));
    #[cfg(feature = "lang-js")]
    {
        // Both packages at once: tsc is only looked for below when node is there.
        let effect = "JavaScript/TypeScript lässt sich nicht ausführen (apt: nodejs node-typescript)";
        let node = version("node", "node", effect, dir);
        // Before Node 22.6 TypeScript runs only through tsc (Debian 13 has Node 20).
        let old = node.level == Level::Ok && myde_core::build::node_version(&node.result).is_some_and(|v| v < (22, 6));
        items.push(node);
        if old && !paths::on_path("tsc") {
            items.push(Item::warn(
                "tsc",
                "nicht installiert",
                "TypeScript-Dateien laufen mit dieser Node-Version nur über tsc (apt: node-typescript)",
            ));
        }
    }
    #[cfg(feature = "lang-java")]
    items.push(version("java", "java", "Java-Dateien lassen sich nicht ausführen (apt: default-jdk)", dir));
    items
}

/// Language servers of the built-in languages besides C (Spec 11.2): checked when switched on in
/// `[lsp.<id>]`, otherwise how to switch them on (they may run project code).
#[cfg(feature = "lsp")]
fn server_items(cfg: &Config, dir: &Path) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    for lang in myde_core::lang::all().into_iter().filter(|l| l.server_runs_code) {
        let default = lang.server.first().copied().unwrap_or("");
        match cfg.lsp.languages.get(lang.id).map(|c| c.command.clone()) {
            Some(cmd) if cmd.first().is_none_or(String::is_empty) => {
                items.push(Item::ok(default, format!("abgeschaltet ([lsp.{}] command = [])", lang.id)))
            }
            Some(cmd) => {
                let name: &'static str = Box::leak(cmd[0].clone().into_boxed_str());
                items.push(version(name, &cmd[0], &format!("keine Sprachfunktionen für {}", lang.name), dir));
            }
            None if items.iter().any(|i| i.name == default) => {}
            None => {
                let on = format!("config.toml [lsp.{}] command = [\"{default}\"…]", lang.id);
                let effect = format!("keine Sprachfunktionen für {} (danach: {on})", lang.name);
                items.push(if installed(default) {
                    // `--version` runs no project code; it finds a rustup link without the component.
                    match version(default, default, &effect, dir) {
                        v if v.level == Level::Ok => Item::ok(default, format!("installiert, aus – einschalten: {on}")),
                        v => v,
                    }
                } else {
                    optional_missing(default, &effect)
                });
            }
        }
    }
    // Without the standard library's sources rust-analyzer sees nothing inside println! & co.
    if items.iter().any(|i| i.name == "rust-analyzer" && i.level == Level::Ok) && crate::lsp::rust_std_missing(dir) {
        let rustup = paths::on_path("rustup");
        items.push(Item::warn(
            "rust-src",
            "nicht installiert",
            if rustup {
                "rust-analyzer sieht nichts in println! & Co.: Umbenennen unvollständig (rustup component add rust-src)"
            } else {
                "rust-analyzer sieht nichts in println! & Co.: Umbenennen unvollständig (apt: rust-src)"
            },
        ));
    }
    // Debian's python3-pylsp only suggests pyflakes: without it pylsp marks no error at all.
    if items.iter().any(|i| i.name == "pylsp" && i.level == Level::Ok) {
        let found = run(Command::new("python3").args(["-c", "import pyflakes"]), dir, LIMIT);
        if !found.is_ok_and(|r| r.status.success()) {
            items.push(Item::warn(
                "pyflakes",
                "nicht installiert",
                "pylsp zeigt keine Fehler in Python-Dateien (apt: python3-pyflakes)",
            ));
        }
    }
    items
}

/// Debian packages of the tools myDE may call besides the C ones, with what they need to be of
/// use (packages are often installed only once); `None`: not in Debian.
pub fn apt_package(prog: &str) -> Option<&'static str> {
    Some(match prog {
        "clangd" => "clangd",
        "rust-analyzer" => "rust-analyzer rust-src",
        "pylsp" => "python3-pylsp python3-pyflakes",
        "gopls" => "gopls",
        "rustfmt" => "rustfmt",
        "black" => "black",
        "gofmt" => "golang-go",
        "shfmt" => "shfmt",
        "shellcheck" => "shellcheck",
        "sqlformat" => "sqlformat",
        "sqlite3" => "sqlite3",
        _ => return None,
    })
}

// Used by the server, formatter and shell checks, which can each be compiled out.
#[cfg(any(feature = "lsp", feature = "format", feature = "lang-shell"))]
/// `prog` can be started: in PATH, or as a versioned build like `clangd-19`.
fn installed(prog: &str) -> bool {
    paths::on_path(prog) || paths::program(prog).is_absolute()
}

// Used by the server, formatter and shell checks, which can each be compiled out.
#[cfg(any(feature = "lsp", feature = "format", feature = "lang-shell"))]
/// A missing optional tool: ⚠ with its apt package where Debian has one, else only named (✓) –
/// a warning nobody on the exam PC can fix helps no one.
fn optional_missing(prog: &'static str, effect: &str) -> Item {
    match apt_package(prog) {
        Some(pkg) => Item::warn(prog, "nicht installiert", format!("{effect} (apt: {pkg})")),
        None => Item::ok(prog, "nicht installiert (optional, nicht in Debian)"),
    }
}

/// Own checkers for files without a language server (`[lint.<id>] command`): there or not.
#[cfg(feature = "lsp")]
fn lint_items(cfg: &Config) -> Vec<Item> {
    let items = cfg.lint.languages.iter().map(|(id, c)| {
        let name: &'static str = Box::leak(format!("[lint.{id}]").into_boxed_str());
        match c.command.first().filter(|p| !p.is_empty()) {
            None => Item::ok(name, "eingebaute Prüfung abgeschaltet (command = [])"),
            Some(p) if installed(p) => Item::ok(name, p.clone()),
            Some(p) => Item::warn(name, format!("{p} nicht gefunden"), "keine Fehleranzeige ohne Sprachserver"),
        }
    });
    items.collect()
}

/// The formatters of the built-in languages besides C (Ctrl+Alt+L, Spec 11.2), one line per
/// program: `[format.<id>] command` or the table's.
#[cfg(feature = "format")]
fn formatter_items(cfg: &Config, dir: &Path) -> Vec<Item> {
    let mut by_prog: Vec<(String, Vec<&'static str>)> = Vec::new();
    for lang in myde_core::lang::all().into_iter().filter(|l| *l != myde_core::Lang::C) {
        let cmd: Vec<String> = match cfg.format.languages.get(lang.id) {
            Some(c) => c.command.clone(),
            None => lang.formatter.iter().map(|a| a.to_string()).collect(),
        };
        let Some(prog) = cmd.first() else { continue };
        match by_prog.iter_mut().find(|(p, _)| p == prog) {
            Some((_, names)) => names.push(lang.name),
            None => by_prog.push((prog.clone(), vec![lang.name])),
        }
    }
    by_prog
        .into_iter()
        .map(|(prog, names)| {
            let name: &'static str = Box::leak(prog.clone().into_boxed_str());
            let effect = format!("kein Ctrl+Alt+L für {}", names.join(", "));
            if installed(&prog) {
                // gofmt has no --version; being there is enough.
                if prog == "gofmt" { Item::ok(name, "installiert") } else { version(name, &prog, &effect, dir) }
            } else {
                optional_missing(name, &effect)
            }
        })
        .collect()
}

/// Shell scripts (exam topic): the shell that runs them, shellcheck for the error display.
#[cfg(feature = "lang-shell")]
fn shell_items(cfg: &Config, dir: &Path) -> Vec<Item> {
    let mut items = Vec::new();
    if features::on(Feature::Run, cfg) {
        items.push(version("bash", "bash", "Shell-Skripte lassen sich nicht ausführen (apt: bash)", dir));
    }
    items.push(if installed("shellcheck") {
        version("shellcheck", "shellcheck", "Fehler in Shell-Skripten nur über bash -n", dir)
    } else {
        optional_missing("shellcheck", "Fehler in Shell-Skripten nur grob über bash -n, keine Hinweise")
    });
    items
}

/// SQL (exam topic): Shift+F10 runs a file with sqlite3, or psql (`[sql] engine = "postgres"`
/// or `-- postgres` in the file). psql is only a must when PostgreSQL is the setting.
#[cfg(feature = "lang-sql")]
fn sql_items(cfg: &Config, dir: &Path) -> Vec<Item> {
    if !features::on(Feature::Run, cfg) {
        return Vec::new();
    }
    let mut v =
        vec![version("sqlite3", "sqlite3", "SQL-Dateien lassen sich nicht ausführen (Shift+F10) (apt: sqlite3)", dir)];
    let postgres = ["postgres", "postgresql", "psql"].contains(&cfg.sql.engine.to_ascii_lowercase().as_str());
    if postgres {
        v.push(version("psql", "psql", "PostgreSQL-Dateien lassen sich nicht ausführen (apt: postgresql-client)", dir));
    } else if myde_core::paths::on_path("psql") {
        v.push(version("psql", "psql", "", dir));
    } else {
        v.push(Item::ok("psql", "nicht installiert – nur für PostgreSQL nötig („-- postgres“ in der Datei)"));
    }
    v
}

/// The Debian packages named in the warnings and problems, in order, once each.
pub fn missing_packages(items: &[Item]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in items.iter().filter(|i| i.level != Level::Ok) {
        for text in [&i.result, &i.effect] {
            for part in text.split("apt: ").skip(1).chain(text.split("apt install ").skip(1)) {
                let list = part.split([')', ';', '–', '\n']).next().unwrap_or("");
                for pkg in list.split_whitespace() {
                    let pkg = pkg.trim_matches(|c: char| c == ',' || c == '.');
                    let valid = !pkg.is_empty()
                        && pkg.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.".contains(c));
                    if valid && !out.iter().any(|p| p == pkg) {
                        out.push(pkg.to_string());
                    }
                }
            }
        }
    }
    out
}

/// The tools of the switched-on features.
/// Libraries myde-gui loads at start (Spec 11.3), with their Debian packages.
const GUI_X11: &[(&str, &str)] = &[
    ("libX11.so.6", "libx11-6"),
    ("libX11-xcb.so.1", "libx11-xcb1"),
    ("libxcb.so.1", "libxcb1"),
    ("libXcursor.so.1", "libxcursor1"),
    ("libXi.so.6", "libxi6"),
    ("libxkbcommon.so.0", "libxkbcommon0"),
    ("libxkbcommon-x11.so.0", "libxkbcommon-x11-0"),
];
const GUI_WAYLAND: &[(&str, &str)] =
    &[("libwayland-client.so.0", "libwayland-client0"), ("libxkbcommon.so.0", "libxkbcommon0")];
const LIB_DIRS: &[&str] = &[
    "/lib/x86_64-linux-gnu",
    "/usr/lib/x86_64-linux-gnu",
    "/lib/aarch64-linux-gnu",
    "/usr/lib/aarch64-linux-gnu",
    "/usr/lib64",
    "/lib64",
    "/usr/lib",
    "/lib",
];
const MONO_FONTS: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
];

/// What decides whether myde-gui would start here.
pub struct GuiFacts {
    /// glibc version (`None`: no glibc, e.g. a musl system).
    pub glibc: Option<String>,
    /// `DISPLAY` / `WAYLAND_DISPLAY` set.
    pub x11: bool,
    pub wayland: bool,
    pub missing_x11: Vec<&'static str>,
    pub missing_wayland: Vec<&'static str>,
    /// File name of the monospace font found.
    pub font: Option<String>,
}

/// `libs` that are in none of `dirs`.
pub fn missing_libs(libs: &[&'static str], dirs: &[&Path]) -> Vec<&'static str> {
    libs.iter().copied().filter(|l| !dirs.iter().any(|d| d.join(l).exists())).collect()
}

/// Informational: could the window program run on this computer (Spec 11.3)? Never a problem – the
/// terminal program works without it.
pub fn gui_item(f: &GuiFacts) -> Item {
    const NAME: &str = "Fenster (GUI)";
    const FALLBACK: &str = "myde im Terminal geht trotzdem";
    let Some(glibc) = &f.glibc else {
        return Item::warn(NAME, "kein glibc", format!("myde-gui läuft hier nicht; {FALLBACK}"));
    };
    let head = format!("glibc {glibc}");
    let x11 = f.x11 && f.missing_x11.is_empty();
    let wayland = f.wayland && f.missing_wayland.is_empty();
    if !x11 && !wayland {
        if !f.x11 && !f.wayland {
            return Item::warn(
                NAME,
                format!("{head} · keine grafische Sitzung"),
                format!("myde-gui braucht eine Desktop-Sitzung; {FALLBACK}"),
            );
        }
        let (session, missing, table) =
            if f.x11 { ("X11", &f.missing_x11, GUI_X11) } else { ("Wayland", &f.missing_wayland, GUI_WAYLAND) };
        let mut apt: Vec<&str> =
            missing.iter().filter_map(|m| table.iter().find(|(l, _)| l == m).map(|(_, p)| *p)).collect();
        if f.font.is_none() {
            apt.push("fonts-dejavu-core");
        }
        return Item::warn(
            NAME,
            format!("{head} · {session}: fehlt {}", missing.join(", ")),
            format!("myde-gui startet nicht (apt: {}); {FALLBACK}", apt.join(" ")),
        );
    }
    let sessions =
        [(x11, "X11"), (wayland, "Wayland")].iter().filter(|s| s.0).map(|s| s.1).collect::<Vec<_>>().join(", ");
    match &f.font {
        Some(font) => Item::ok(NAME, format!("{head} · {sessions} · {font}")),
        None => Item::warn(
            NAME,
            format!("{head} · {sessions} · keine Monospace-Schrift"),
            format!("myde-gui startet nicht (apt: fonts-dejavu-core); {FALLBACK}"),
        ),
    }
}

fn gui(dir: &Path) -> Item {
    let glibc = run(Command::new("getconf").arg("GNU_LIBC_VERSION"), dir, LIMIT)
        .ok()
        .filter(|r| r.status.success())
        .and_then(|r| first_line(&r.out).strip_prefix("glibc ").map(str::to_string));
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    let dirs: Vec<&Path> = LIB_DIRS.iter().map(Path::new).collect();
    let names = |t: &[(&'static str, &str)]| t.iter().map(|(l, _)| *l).collect::<Vec<_>>();
    let font = run(Command::new("fc-match").args(["-f", "%{file}", "monospace:style=Regular"]), dir, LIMIT)
        .ok()
        .filter(|r| r.status.success())
        .map(|r| r.out.trim().to_string())
        .filter(|f| Path::new(f).is_file())
        .or_else(|| MONO_FONTS.iter().find(|f| Path::new(f).is_file()).map(|f| f.to_string()))
        .map(|f| Path::new(&f).file_name().map_or(f.clone(), |n| n.to_string_lossy().into_owned()));
    gui_item(&GuiFacts {
        glibc,
        x11: set("DISPLAY"),
        wayland: set("WAYLAND_DISPLAY"),
        missing_x11: missing_libs(&names(GUI_X11), &dirs),
        missing_wayland: missing_libs(&names(GUI_WAYLAND), &dirs),
        font,
    })
}

fn tool_items(cfg: &Config, dir: &Path) -> Vec<Item> {
    let on = |f| features::on(f, cfg);
    let mut items = Vec::new();
    if on(Feature::Run) {
        let gcc = gcc(cfg, dir);
        let ok = gcc.level == Level::Ok;
        items.push(gcc);
        if ok {
            items.push(build_flags(cfg, dir));
            #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
            items.push(m32(cfg, dir));
        }
    }
    #[cfg(feature = "lsp")]
    if on(Feature::Lsp) {
        items.push(clangd(cfg, dir, CLANGD_LIMIT));
        items.extend(server_items(cfg, dir));
        items.extend(lint_items(cfg));
    }
    #[cfg(feature = "format")]
    if on(Feature::Format) {
        items.push(clang_format(cfg, dir));
        items.extend(formatter_items(cfg, dir));
    }
    items.push(man_pages(cfg, dir));
    if on(Feature::Run) {
        items.push(version("make", "make", "Makefile-Projekte lassen sich nicht bauen (apt: make)", dir));
        items.push(version("cmake", "cmake", "CMake-Projekte lassen sich nicht bauen (apt: cmake)", dir));
        items.extend(language_tools(cfg, dir));
    }
    #[cfg(feature = "lang-shell")]
    items.extend(shell_items(cfg, dir));
    #[cfg(feature = "lang-sql")]
    items.extend(sql_items(cfg, dir));
    #[cfg(feature = "debugger")]
    if on(Feature::Debugger) {
        items.push(gdb(cfg, dir));
    }
    if on(Feature::Git) {
        items.push(version("git", "git", "Git-Funktionen (Ctrl+K, Änderungen am Rand) fehlen (apt: git)", dir));
    }
    items.push(version("kitty", "kitty", "myDE läuft im vorhandenen Terminal; manche Tasten fehlen (apt: kitty)", dir));
    #[cfg(feature = "media")]
    if on(Feature::Media) {
        items.extend(notes_tools(cfg, dir));
    }
    items
}

pub fn run_all(cfg: &Config, config_dir: &Path, dir: &Path) -> Vec<Item> {
    let mut items = tool_items(cfg, dir);
    items.push(terminal_item(query_tty(), std::env::var("TERM").ok(), std::env::var("COLORTERM").ok()));
    items.push(gui(dir));
    items.push(clipboard(cfg));
    items.push(utf8());
    items.push(backups());
    items.push(settings(config_dir));
    #[cfg(feature = "notes")]
    if features::on(Feature::Notes, cfg) {
        items.push(notes(config_dir));
    }
    items.push(features_item(cfg));
    recommend_gui(&mut items);
    items
}

/// Without kitty, in a terminal that swallows keys, while the window program would run: say so
/// where the keys are missing (myde-gui has them all).
pub fn recommend_gui(items: &mut [Item]) {
    let gui_ok = items.iter().any(|i| i.name == "Fenster (GUI)" && i.level == Level::Ok);
    if !gui_ok {
        return;
    }
    // An empty effect is the unchecked terminal (no controlling terminal): nothing known to be missing.
    for i in items
        .iter_mut()
        .filter(|i| (i.name == "kitty" || i.name == "Terminal") && i.level != Level::Ok && !i.effect.is_empty())
    {
        i.effect += " – besser: myde-gui (eigenes Fenster, alle Tasten)";
    }
}

pub fn main() -> ExitCode {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    // In the backup folder: /tmp may be noexec or full on a locked-down PC.
    let base = match paths::state_choice() {
        StateDir::Home(p) | StateDir::Beside(p) => p,
        StateDir::Unwritable(_) => std::env::temp_dir(),
    };
    let dir = base.join(format!("check-{}-{nanos}", std::process::id()));
    if let Err(e) = paths::create_private_dir(&dir) {
        eprintln!("myde --check: {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    let config_dir = paths::config_dir();
    let (cfg, _) = Config::load(&config_dir);
    let items = run_all(&cfg, &config_dir, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    print!("{}", render(&items, std::io::stdout().is_terminal()));
    if items.iter().any(|i| i.level == Level::Fail) { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-check-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn settings_names_the_problem_of_every_user_file() {
        let d = tmp("settings-all");
        let item = settings(&d);
        assert_eq!(item.level, Level::Ok, "{item:?}");
        std::fs::write(d.join("config.toml"), "[editor]\nautopair = false\n").unwrap();
        std::fs::write(
            d.join("keymap.xml"),
            "<keymap name=\"u\"><action id=\"A\"><keyboard-shortcut first-keystroke=\"ctrl ä\"/></action></keymap>",
        )
        .unwrap();
        let item = settings(&d);
        assert_eq!(item.level, Level::Warn, "{item:?}");
        assert!(item.result.contains("[editor] autopair") && item.result.contains("unbekannte Taste"), "{item:?}");
        std::fs::write(d.join("glossary.toml"), "[[entry]\n").unwrap();
        std::fs::write(d.join("templates.toml"), "[[template]]\nabbr = \"zwei worte\"\ntext = \"x\"\n").unwrap();
        let item = settings(&d);
        assert_eq!(item.level, Level::Fail, "{item:?}");
        for part in ["[editor] autopair", "keymap.xml", "templates.toml", "glossary.toml"] {
            let built = part != "templates.toml" || cfg!(feature = "templates");
            assert_eq!(item.result.contains(part), built, "{part}: {item:?}");
        }
    }

    #[cfg(all(feature = "run", feature = "lang-python", feature = "lang-go"))]
    #[test]
    fn language_tools_are_checked_when_built_in() {
        let d = tmp("lang-tools");
        let names: Vec<&str> = tool_items(&Config::default(), &d).iter().map(|i| i.name).collect();
        assert!(names.contains(&"python3") && names.contains(&"go"), "{names:?}");
        let off = Config { features: toml::from_str("run = false\n").unwrap(), ..Config::default() };
        let names: Vec<&str> = tool_items(&off, &d).iter().map(|i| i.name).collect();
        assert!(!names.contains(&"python3"), "only for Shift+F10: {names:?}");
    }

    #[cfg(all(feature = "lsp", feature = "lang-python"))]
    #[test]
    fn language_servers_are_named_and_checked_when_switched_on() {
        let d = tmp("servers");
        let items = server_items(&Config::default(), &d);
        let py = items.iter().find(|i| i.name == "pylsp").expect("pylsp listed");
        assert!(format!("{} {}", py.result, py.effect).contains("[lsp.python]"), "how to switch it on: {py:?}");
        let cfg: Config = toml::from_str("[lsp.python]\ncommand = [\"myde-no-such-server\"]\n").unwrap();
        let items = server_items(&cfg, &d);
        let py = items.iter().find(|i| i.name == "myde-no-such-server").expect("own command");
        assert_eq!(py.level, Level::Warn);
    }

    #[cfg(feature = "format")]
    #[test]
    fn formatter_answer_outside_the_text_is_a_warning() {
        let d = tmp("format-bad");
        let xml = "<replacements><replacement offset='99' length='3'>x</replacement></replacements>";
        let cfg: Config =
            toml::from_str(&format!("[format]\ncommand = [\"sh\", \"-c\", \"echo \\\"{xml}\\\"\"]\n")).unwrap();
        assert_eq!(clang_format(&cfg, &d).level, Level::Warn);
    }

    #[test]
    fn switched_off_features_skip_their_tools_and_are_named() {
        let d = tmp("features-off");
        let cfg = Config {
            features: toml::from_str(
            "lsp = false\nformat = false\nrun = false\nterminal = false\nnotes = false\nfind_in_path = false\ntemplates = false\n",
            )
            .unwrap(),
            ..Config::default()
        };
        let names: Vec<&str> = tool_items(&cfg, &d).iter().map(|i| i.name).collect();
        for gone in ["gcc", "clangd", "clang-format", "make", "cmake", "pdftotext", "Betrachter"] {
            assert!(!names.contains(&gone), "{gone} in {names:?}");
        }
        let f = features_item(&cfg);
        assert_eq!(f.level, Level::Ok);
        assert!(f.result.contains("lsp") && f.result.contains("media"), "{}", f.result);
        assert!(!features_item(&Config::default()).result.contains("aus:"));
    }

    #[cfg(feature = "media")]
    #[test]
    fn notes_tools_respect_the_settings() {
        let d = tmp("notes-tools");
        let mut cfg = Config::default();
        cfg.notes.pdf_text = vec![];
        cfg.notes.viewer = vec!["mein-betrachter-gibt-es-nicht".into()];
        let items = notes_tools(&cfg, &d);
        assert_eq!((items[0].name, items[0].level), ("pdftotext", Level::Ok), "{:?}", items[0].result);
        assert!(items[0].result.contains("abgeschaltet"), "{}", items[0].result);
        assert_eq!(items[1].level, Level::Warn);
        assert!(!items[1].effect.contains("xdg-utils"), "own viewer: {}", items[1].effect);
        assert!(items[1].effect.contains("[notes] viewer"), "{}", items[1].effect);
    }

    #[test]
    fn missing_packages_are_collected_into_one_apt_line() {
        let items = [
            Item::ok("gcc", "gcc 14"),
            Item::fail("clangd", "nicht gefunden", "nur einfache Completion (apt: clangd)"),
            Item::warn(
                "clang-format",
                "clang-format nicht gefunden – sudo apt install clang-format",
                "x (apt: clang-format)",
            ),
            Item::warn("man-Seiten", "fehlen", "Ctrl+Q ohne man-Seiten (apt: man-db manpages-dev)"),
            Item::warn("Terminal", "Konsole", "Tasten fehlen (Anleitung „Terminal ohne kitty“)"),
            Item::ok("jdtls", "nicht installiert (optional, nicht in Debian)"),
        ];
        assert_eq!(missing_packages(&items), ["clangd", "clang-format", "man-db", "manpages-dev"]);
        assert!(render(&items, false).ends_with("sudo apt install clangd clang-format man-db manpages-dev\n"));
        assert!(!render(&items[..1], false).contains("apt install"), "nothing missing, no line");
    }

    #[test]
    fn the_window_program_is_recommended_where_keys_are_missing() {
        let mut items = [
            Item::warn("kitty", "nicht gefunden", "manche Tasten fehlen (apt: kitty)"),
            Item::warn("Terminal", "Konsole 25", "Ctrl+Shift-Tasten fehlen"),
            Item::ok("Fenster (GUI)", "glibc 2.41 · X11"),
        ];
        recommend_gui(&mut items);
        assert!(items[0].effect.contains("myde-gui") && items[1].effect.contains("myde-gui"));
        let mut no_gui =
            [Item::warn("kitty", "nicht gefunden", "x"), Item::warn("Fenster (GUI)", "keine Sitzung", "y")];
        recommend_gui(&mut no_gui);
        assert!(!no_gui[0].effect.contains("myde-gui"));
    }

    #[cfg(all(feature = "lang-shell", feature = "lang-sql", feature = "run"))]
    #[test]
    fn shell_and_sql_tools_are_checked() {
        let d = tmp("sh-sql");
        let names: Vec<&str> = tool_items(&Config::default(), &d).iter().map(|i| i.name).collect();
        for want in ["bash", "shellcheck", "sqlite3"] {
            assert!(names.contains(&want), "{want} in {names:?}");
        }
    }

    #[cfg(feature = "format")]
    #[test]
    fn formatters_are_listed_once_per_program() {
        let d = tmp("formatters");
        let items = formatter_items(&Config::default(), &d);
        let mut names: Vec<&str> = items.iter().map(|i| i.name).collect();
        let n = names.len();
        names.dedup();
        assert_eq!(names.len(), n, "{names:?}");
        assert!(!names.contains(&"clang-format"), "C has its own line");
        let cfg: Config = toml::from_str("[format.shellscript]\ncommand = [\"myde-kein-formatierer\"]\n").unwrap();
        if myde_core::lang::built("lang-shell") {
            let items = formatter_items(&cfg, &d);
            let own = items.iter().find(|i| i.name == "myde-kein-formatierer").expect("own command checked");
            assert_eq!(own.level, Level::Ok, "not in Debian: named, no warning");
        }
    }

    #[test]
    fn summary_counts_problems_and_warnings() {
        let ok = Item::ok("a", "x");
        let warn = Item::warn("b", "y", "z");
        let fail = Item::fail("c", "y", "z");
        assert_eq!(summary(std::slice::from_ref(&ok)), "Alles bereit.");
        assert_eq!(summary(&[ok, warn.clone(), fail.clone(), fail.clone()]), "2 Probleme, 1 Warnung.");
        assert_eq!(summary(&[warn.clone(), warn]), "2 Warnungen.");
        assert_eq!(summary(&[fail]), "1 Problem.");
    }

    #[test]
    fn render_marks_each_line_and_colors_only_on_request() {
        let items =
            [Item::ok("gcc", "gcc 12"), Item::fail("clangd", "nicht gefunden", "keine Completion (apt: clangd)")];
        let plain = render(&items, false);
        assert_eq!(
            plain,
            "✓ gcc               gcc 12\n✗ clangd            nicht gefunden\n  → keine Completion (apt: clangd)\n1 Problem.\n\
             Fehlende Pakete auf einmal: sudo apt install clangd\n"
        );
        assert!(!plain.contains('\x1b'));
        assert!(render(&items, true).contains("\x1b[31m✗\x1b[0m"));
        let long = render(&[Item::ok("bash-language-server", "aus")], false);
        assert!(long.starts_with("✓ bash-language-server aus\n"), "{long:?}");
    }

    #[test]
    fn run_reports_missing_programs_and_output() {
        let d = tmp("run");
        assert!(matches!(run(&mut Command::new("myde-gibt-es-nicht"), &d, LIMIT), Err(RunError::NotFound)));
        let r = run(Command::new("sh").args(["-c", "echo eins; echo zwei >&2; exit 3"]), &d, LIMIT).ok().unwrap();
        assert_eq!(r.status.code(), Some(3));
        assert_eq!(r.out, "eins\nzwei\n");
    }

    #[test]
    fn run_kills_a_program_after_the_time_limit() {
        let d = tmp("limit");
        let start = std::time::Instant::now();
        let r = run(Command::new("sleep").arg("30"), &d, Duration::from_millis(200));
        assert!(matches!(r, Err(RunError::Timeout)));
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn utf8_comes_from_the_first_set_locale_variable() {
        let s = |v: &str| Some(v.to_string());
        assert!(utf8_locale([None, None, s("de_DE.UTF-8")]));
        assert!(utf8_locale([s(""), s("C.utf8"), s("C")]));
        assert!(!utf8_locale([s("C"), None, s("de_DE.UTF-8")]));
        assert!(!utf8_locale([None, None, None]));
    }

    #[cfg(feature = "lsp")]
    fn lsp(cmd: &[&str]) -> Config {
        let mut c = Config::default();
        c.lsp.command = cmd.iter().map(|s| s.to_string()).collect();
        c
    }

    #[cfg(feature = "lsp")]
    #[test]
    fn clangd_that_never_answers_fails_within_the_limit() {
        let d = tmp("clangd-hang");
        let start = std::time::Instant::now();
        let item = clangd(&lsp(&["sleep", "60"]), &d, Duration::from_secs(1));
        assert_eq!(item.level, Level::Fail, "{item:?}");
        assert_eq!(item.result, "antwortet nicht");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[cfg(feature = "lsp")]
    #[test]
    fn missing_or_disabled_clangd() {
        let d = tmp("clangd-missing");
        let item = clangd(&lsp(&["myde-clangd-fehlt"]), &d, Duration::from_secs(1));
        assert_eq!((item.level, item.result.as_str()), (Level::Fail, "nicht gefunden"));
        assert!(item.effect.ends_with("(apt: clangd)"), "{item:?}");
        assert_eq!(clangd(&lsp(&[]), &d, Duration::from_secs(1)).level, Level::Warn);
    }

    #[cfg(feature = "lsp")]
    #[test]
    fn real_clangd_completes_struct_fields() {
        if Command::new("clangd").arg("--version").output().is_err() {
            eprintln!("clangd fehlt – Test übersprungen");
            return;
        }
        let d = tmp("clangd-real");
        let item = clangd(&Config::default(), &d, CLANGD_LIMIT);
        assert_eq!(item.level, Level::Ok, "{item:?}");
        assert!(item.result.contains("clangd"), "{item:?}");
    }

    #[test]
    fn replies_from_kitty_and_from_a_plain_terminal() {
        let kitty = parse_replies(b"\x1bP>|kitty(0.42.1)\x1b\\\x1b[?0u\x1b[?62;c");
        assert_eq!(kitty, Replies { name: Some("kitty(0.42.1)".into()), kitty_keys: true, complete: true });
        let vte = parse_replies(b"\x1b[?65;1;9c");
        assert_eq!(vte, Replies { name: None, kitty_keys: false, complete: true });
    }

    #[test]
    fn clipboard_item_names_the_tool_or_what_to_install() {
        let item = clipboard_item(false, true, |t| t == "xsel");
        assert_eq!((item.level, item.result.as_str()), (Level::Ok, "xsel"));
        let item = clipboard_item(true, true, |t| t == "wl-copy");
        assert_eq!((item.level, item.result.as_str()), (Level::Ok, "wl-copy"));
        let item = clipboard_item(true, false, |_| false);
        assert_eq!((item.level, item.result.as_str()), (Level::Warn, "wl-copy nicht gefunden"));
        let item = clipboard_item(false, true, |_| false);
        assert_eq!(item.result, "xclip, xsel nicht gefunden");
        assert_eq!(item.effect, "Kopieren in andere Programme (Browser, Abgabe) geht nicht (apt: xclip)");
        let item = clipboard_item(false, false, |_| false);
        assert_eq!((item.level, item.result.as_str()), (Level::Ok, "nicht geprüft (keine Desktop-Sitzung)"));
    }

    #[test]
    fn incomplete_replies_are_not_complete() {
        assert!(!parse_replies(b"\x1bP>|xterm(390)\x1b\\").complete);
        assert!(!parse_replies(b"").complete);
    }

    #[test]
    fn terminal_item_texts() {
        let s = |v: &str| Some(v.to_string());
        let full = Replies { name: s("kitty(0.42.1)"), kitty_keys: true, complete: true };
        let item = terminal_item(Some(full), s("xterm-kitty"), s("truecolor"));
        assert_eq!((item.level, item.result.as_str()), (Level::Ok, "kitty(0.42.1), TERM=xterm-kitty"));
        let plain = Replies { name: None, kitty_keys: false, complete: true };
        let item = terminal_item(Some(plain), s("xterm-256color"), None);
        assert_eq!(item.level, Level::Warn);
        assert_eq!(item.result, "unbekannt, TERM=xterm-256color");
        assert_eq!(
            item.effect,
            "Ctrl+Shift-Tasten und doppeltes Shift fehlen – myDE nimmt Alt+Shift (Anleitung „Terminal ohne kitty“); Farben vereinfacht"
        );
        let silent = terminal_item(Some(Replies::default()), None, s("24bit"));
        assert_eq!(silent.result, "antwortet nicht, TERM=?");
        assert_eq!(terminal_item(None, None, None).result, "nicht geprüft (kein Terminal)");
    }

    #[cfg(feature = "debugger")]
    #[test]
    fn gdb_needs_version_14_for_the_debugger() {
        let ok = gdb_item(Ok("GNU gdb (Debian 16.3-1) 16.3\nCopyright".into()));
        assert_eq!((ok.level, ok.result.as_str()), (Level::Ok, "GNU gdb (Debian 16.3-1) 16.3"));
        let old = gdb_item(Ok("GNU gdb (Debian 13.1-3) 13.1".into()));
        assert_eq!(old.level, Level::Warn);
        assert!(old.effect.contains("≥ 14"), "{}", old.effect);
        let none = gdb_item(Err("nicht gefunden".into()));
        assert_eq!((none.level, none.result.as_str()), (Level::Warn, "nicht gefunden"));
        assert!(none.effect.contains("apt: gdb"));
    }

    #[cfg(feature = "debugger")]
    #[test]
    fn the_configured_gdb_is_checked_and_named() {
        let d = tmp("own-gdb");
        let cfg: Config = toml::from_str("[debugger]\ncommand = [\"myde-kein-gdb\", \"-nx\"]\n").unwrap();
        let item = gdb(&cfg, &d);
        assert_eq!((item.level, item.result.as_str()), (Level::Warn, "myde-kein-gdb: nicht gefunden"));
        assert!(!item.effect.contains("apt:") && item.effect.contains("[debugger] command"), "{}", item.effect);
        // Its arguments come before --version: `sh -c :` answers, but with no version.
        let cfg: Config = toml::from_str("[debugger]\ncommand = [\"sh\", \"-c\", \":\"]\n").unwrap();
        assert_eq!(gdb(&cfg, &d).level, Level::Warn);
        // [] is plain gdb, unnamed as before.
        let cfg: Config = toml::from_str("[debugger]\ncommand = []\n").unwrap();
        assert!(!gdb(&cfg, &d).result.starts_with("gdb:"));
    }

    fn facts() -> GuiFacts {
        GuiFacts {
            glibc: Some("2.41".into()),
            x11: true,
            wayland: false,
            missing_x11: Vec::new(),
            missing_wayland: Vec::new(),
            font: Some("DejaVuSansMono.ttf".into()),
        }
    }

    #[test]
    fn window_item_names_glibc_session_and_font() {
        let item = gui_item(&facts());
        assert_eq!((item.level, item.result.as_str()), (Level::Ok, "glibc 2.41 · X11 · DejaVuSansMono.ttf"));
        let both = gui_item(&GuiFacts { wayland: true, ..facts() });
        assert_eq!(both.result, "glibc 2.41 · X11, Wayland · DejaVuSansMono.ttf");
    }

    #[test]
    fn window_item_warns_with_the_missing_pieces() {
        let musl = gui_item(&GuiFacts { glibc: None, ..facts() });
        assert_eq!((musl.level, musl.result.as_str()), (Level::Warn, "kein glibc"));
        let none = gui_item(&GuiFacts { x11: false, ..facts() });
        assert_eq!((none.level, none.result.as_str()), (Level::Warn, "glibc 2.41 · keine grafische Sitzung"));
        let libs = gui_item(&GuiFacts { missing_x11: vec!["libX11-xcb.so.1", "libXi.so.6"], ..facts() });
        assert_eq!(libs.level, Level::Warn);
        assert_eq!(libs.result, "glibc 2.41 · X11: fehlt libX11-xcb.so.1, libXi.so.6");
        assert!(libs.effect.contains("apt: libx11-xcb1 libxi6"), "{}", libs.effect);
        // Wayland works even when X11 libraries are missing.
        let wl = gui_item(&GuiFacts { wayland: true, missing_x11: vec!["libXi.so.6"], ..facts() });
        assert_eq!((wl.level, wl.result.as_str()), (Level::Ok, "glibc 2.41 · Wayland · DejaVuSansMono.ttf"));
        let font = gui_item(&GuiFacts { font: None, ..facts() });
        assert_eq!((font.level, font.result.as_str()), (Level::Warn, "glibc 2.41 · X11 · keine Monospace-Schrift"));
        assert!(font.effect.contains("fonts-dejavu-core"));
        assert!([musl, none, libs, font].iter().all(|i| i.effect.contains("myde im Terminal")));
    }

    #[test]
    fn missing_libraries_are_found_in_the_given_folders() {
        let dir = tmp("libs");
        std::fs::write(dir.join("libX11.so.6"), "").unwrap();
        let missing = missing_libs(&["libX11.so.6", "libXi.so.6"], &[dir.as_path(), Path::new("/nonexistent")]);
        assert_eq!(missing, vec!["libXi.so.6"]);
    }
}

#[cfg(test)]
mod qa_tests {
    use super::*;

    /// Without a controlling terminal the Terminal point is only "nicht geprüft": no effect to
    /// extend, and nothing known about missing keys – no "→  – besser: myde-gui" line.
    #[test]
    fn an_unchecked_terminal_gets_no_recommendation() {
        let mut items = [
            terminal_item(None, None, None),
            Item::warn("kitty", "nicht gefunden", "manche Tasten fehlen (apt: kitty)"),
            Item::ok("Fenster (GUI)", "glibc 2.41 · X11"),
        ];
        recommend_gui(&mut items);
        assert_eq!(items[0].effect, "", "{:?}", items[0]);
        assert!(items[1].effect.contains("myde-gui"));
        assert!(!render(&items, false).contains("→  –"), "{}", render(&items, false));
    }
}

#[cfg(test)]
mod qa2_tests {
    use super::*;

    /// Libraries and font missing together: both packages in the first run, there may be no second.
    #[test]
    fn window_item_names_libraries_and_font_at_once() {
        let item = gui_item(&GuiFacts {
            glibc: Some("2.41".into()),
            x11: true,
            wayland: false,
            missing_x11: vec!["libXi.so.6"],
            missing_wayland: Vec::new(),
            font: None,
        });
        assert_eq!(missing_packages(&[item]), ["libxi6", "fonts-dejavu-core"]);
    }

    #[test]
    fn libraries_are_searched_on_both_release_architectures() {
        for arch in ["x86_64", "aarch64"] {
            assert!(LIB_DIRS.contains(&format!("/usr/lib/{arch}-linux-gnu").as_str()), "{arch}");
        }
    }
}

#[cfg(all(test, any(target_arch = "x86_64", target_arch = "x86")))]
mod ex1_tests {
    use super::*;

    /// `-m32` without gcc-multilib: ⚠ that names the package for the apt line.
    #[test]
    fn m32_item_names_gcc_multilib() {
        assert_eq!(m32_item(Ok(())).level, Level::Ok);
        let msg = "/usr/include/stdio.h:28:10: fatal error: bits/libc-header-start.h: No such file or directory";
        let item = m32_item(Err(format!("Bauen gescheitert: {msg}")));
        assert_eq!(item.level, Level::Warn);
        assert!(item.result.contains("bits/libc-header-start.h"), "{item:?}");
        assert_eq!(missing_packages(&[item]), ["gcc-multilib"]);
        assert_eq!(missing_packages(&[m32_item(Err("antwortet nicht".into()))]), ["gcc-multilib"]);
    }

    /// The real compiler, if there is one: either result is fine, but fast and with no files left.
    #[test]
    fn m32_check_is_fast_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("myde-check-m32-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = Instant::now();
        let item = m32(&Config::default(), &dir);
        assert!(t.elapsed() < Duration::from_secs(10), "{item:?}");
        assert_eq!(item.name, "gcc -m32");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir(&dir).unwrap();
    }
}
