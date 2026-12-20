//! Change Signature (`Ctrl+F6`, Spec 13.4): clangd and a project scan find the declarations and
//! calls of a function; a dialog edits the parameter list; every place gets the new list.

use crate::app::App;
use crate::lsp::Pending;
use crate::overlay::Overlay;
use myde_core::decl::word_hits;
use myde_core::lexer::Lang;
use myde_core::signature::{call_parens_in, is_declaration_in, param_name, parts_in, side_effect};
use myde_core::text::word_at;
use myde_core::textpos::{from_lsp_in, to_lsp_in};
use myde_core::{Rope, project};
use myde_lsp::protocol::{FileEdits, LspPos, parse_locations, path_to_uri, pos_json};
use myde_lsp::serde_json::{Value, json};
use myde_tui::field::TextField;
use myde_tui::input;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const MAX_FILES: usize = 5000;
const MAX_BYTES: u64 = 1 << 20;

/// The questions to clangd before the dialog opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Definition,
    References,
    Declaration,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SigFlow {
    word: String,
    from: (PathBuf, usize),
    version: u64,
    step: Step,
    places: Vec<(PathBuf, LspPos)>,
}

/// A place of the function: its parentheses (char positions in that file's text).
#[derive(Clone, Debug, PartialEq)]
struct Place {
    open: usize,
    close: usize,
    declaration: bool,
    /// Ranges of the arguments or parameters.
    parts: Vec<(usize, usize)>,
}

/// One file with places: its text when the dialog opened and the version of its tab.
#[derive(Clone, Debug, PartialEq)]
struct FilePlaces {
    rope: Rope,
    version: Option<u64>,
    places: Vec<Place>,
}

/// A row of the dialog: the parameter declaration and which old parameter it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub field: TextField,
    pub origin: Option<usize>,
}

/// The Change Signature dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct SignatureState {
    pub name: String,
    pub rows: Vec<Row>,
    pub selected: usize,
    old: Vec<String>,
    files: HashMap<PathBuf, FilePlaces>,
    /// The definition's body (file, `{`, `}`) for renamed parameters.
    body: Option<(PathBuf, usize, usize)>,
}

fn is_c_like(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()), Some("c" | "h" | "cpp" | "hpp" | "cc" | "hh" | "cxx" | "hxx"))
}

impl App {
    /// `ChangeSignature` (Ctrl+F6) on the function name at the caret.
    pub fn change_signature(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let (a, b) = word_at(rope, head);
        if a == b {
            return self.set_status("Kein Name am Caret");
        }
        let flow = SigFlow {
            word: rope.slice(a..b).to_string(),
            from: (dv.doc.path.clone(), head),
            version: dv.doc.version(),
            step: Step::Definition,
            places: Vec::new(),
        };
        self.signature_ask(flow);
    }

    fn signature_ask(&mut self, flow: SigFlow) {
        let Some(dv) = self.active_doc() else { return };
        let enc = self.lsp.enc_of(&dv.doc.path);
        let pos = pos_json(to_lsp_in(dv.doc.rope(), flow.from.1, enc));
        let doc = json!({"uri": path_to_uri(&flow.from.0)});
        let (method, params) = match flow.step {
            Step::Definition => ("textDocument/definition", json!({"textDocument": doc, "position": pos})),
            Step::References => (
                "textDocument/references",
                json!({"textDocument": doc, "position": pos, "context": {"includeDeclaration": true}}),
            ),
            Step::Declaration => ("textDocument/declaration", json!({"textDocument": doc, "position": pos})),
        };
        self.lsp.sync(&self.docs);
        if self.lsp.request(method, params, Pending::ChangeSig(Box::new(flow))).is_none() {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_signature_flow(&mut self, result: Result<Value, String>, mut flow: SigFlow) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.sels().primary().head, d.doc.version()));
        if here != Some((flow.from.0.clone(), flow.from.1, flow.version)) || !matches!(self.overlay, Overlay::None) {
            return;
        }
        let v = match result {
            Ok(v) => v,
            // Without declaration lookup the references are enough.
            Err(_) if flow.step == Step::Declaration => Value::Null,
            Err(e) => return self.set_error(format!("Signatur ändern nicht möglich: {e}")),
        };
        for (p, r) in parse_locations(&v) {
            if !flow.places.contains(&(p.clone(), r.0)) {
                flow.places.push((p, r.0));
            }
        }
        flow.step = match flow.step {
            Step::Definition => Step::References,
            Step::References => Step::Declaration,
            Step::Declaration => return self.open_signature(flow),
        };
        self.signature_ask(flow);
    }

    /// The text of `path`: its tab, else the file (also for a hex view, which shows a dump).
    fn text_of(&self, path: &Path) -> Option<(Rope, Option<u64>)> {
        match self.docs.iter().find(|d| d.doc.path == path && d.hex.is_none()) {
            Some(d) => Some((d.doc.rope().clone(), Some(d.doc.version()))),
            None => Some((Rope::from_str(&crate::refactor::disk_text(path, MAX_BYTES)?), None)),
        }
    }

    fn open_signature(&mut self, flow: SigFlow) {
        let name = flow.word.clone();
        let n = name.chars().count();
        // Places by file: clangd's, and outside open tabs also the project scan's (clangd knows
        // only open files completely).
        let mut at: HashMap<PathBuf, Vec<usize>> = HashMap::new();
        let mut texts: HashMap<PathBuf, (Rope, Option<u64>)> = HashMap::new();
        for (path, pos) in &flow.places {
            if !texts.contains_key(path) {
                let Some(t) = self.text_of(path) else {
                    return self.set_error(format!("{} nicht lesbar – nichts geändert", path.display()));
                };
                texts.insert(path.clone(), t);
            }
            let rope = &texts[path].0;
            at.entry(path.clone()).or_default().push(from_lsp_in(rope, *pos, self.lsp.enc_of(path)));
        }
        let listing = project::list_files(&self.root, MAX_FILES);
        for rel in listing.files.into_iter().filter(|f| is_c_like(f)) {
            let path = self.root.join(rel);
            // An open tab clangd knows completely; other files it may know only in part.
            if self.docs.iter().any(|d| d.doc.path == path && d.hex.is_none()) && at.contains_key(&path) {
                continue;
            }
            let Some(t) = texts.get(&path).cloned().or_else(|| self.text_of(&path)) else { continue };
            let text = t.0.to_string();
            if !text.contains(&name) {
                continue;
            }
            for (line, col) in word_hits(&text, Lang::from_path(&path), &name) {
                let pos = t.0.line_to_char(line) + col;
                // `p.sum`, `p->sum`: a member of the same name.
                let mut q = pos;
                while q > 0 && t.0.char(q - 1).is_whitespace() {
                    q -= 1;
                }
                let member =
                    q > 0 && (t.0.char(q - 1) == '.' || (q > 1 && t.0.char(q - 1) == '>' && t.0.char(q - 2) == '-'));
                if !member {
                    at.entry(path.clone()).or_default().push(pos);
                }
            }
            texts.entry(path).or_insert(t);
        }
        // Each place: the name stands there, then `(…)`; problems wait until it is clear which
        // places belong to the function.
        let mut found: Vec<(PathBuf, usize, Result<Place, String>)> = Vec::new();
        let mut definitions: Vec<(PathBuf, usize, usize, bool)> = Vec::new();
        for (path, mut list) in at {
            list.sort();
            list.dedup();
            let rope = texts[&path].0.clone();
            let lang = Lang::from_path(&path);
            // Lexed once per file: per place it would be quadratic (a function called 300 times).
            let structure = myde_core::decl::structure(&rope, lang);
            for pos in list {
                if word_at(&rope, pos) != (pos, pos + n) || rope.slice(pos..pos + n) != name.as_str() {
                    let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    return self.set_error(format!("{file} wurde geändert – nichts gemacht, bitte nochmals"));
                }
                let place = match call_parens_in(&rope, &structure, pos) {
                    None => Err(format!(
                        "„{name}“ steht ohne Aufruf da (Funktionszeiger, Makro oder gleichnamige Variable) – Signatur bitte von Hand"
                    )),
                    Some((open, close)) => {
                        let declaration = is_declaration_in(&rope, &structure, pos);
                        if declaration {
                            if let Some((a, b)) = definition_body(&rope, lang, close) {
                                let line_start = rope.line_to_char(rope.char_to_line(pos));
                                let is_static =
                                    rope.slice(line_start..pos).to_string().split_whitespace().any(|w| w == "static");
                                definitions.push((path.clone(), a, b, is_static));
                            }
                        }
                        Ok(Place { open, close, declaration, parts: parts_in(&rope, &structure, open, close) })
                    }
                };
                found.push((path.clone(), pos, place));
            }
        }
        if definitions.len() > 1 {
            return self.set_status(format!(
                "Mehrere Funktionen „{name}“ im Projekt (z. B. static in zwei Dateien) – nicht eindeutig, bitte von Hand"
            ));
        }
        // A static function lives in its file only.
        if let Some((def_file, _, _, true)) = definitions.first() {
            let def_file = def_file.clone();
            found.retain(|(p, _, _)| *p == def_file);
        }
        let mut files: HashMap<PathBuf, FilePlaces> = HashMap::new();
        let mut params: Option<Vec<String>> = None;
        for (path, _, place) in found {
            let place = match place {
                Ok(p) => p,
                Err(msg) => return self.set_status(msg),
            };
            let entry = files.entry(path.clone()).or_insert_with(|| {
                let (rope, version) = texts[&path].clone();
                FilePlaces { rope, version, places: Vec::new() }
            });
            if place.declaration {
                let rope = &entry.rope;
                let list: Vec<String> = place.parts.iter().map(|&(a, b)| rope.slice(a..b).to_string()).collect();
                let list = if list == ["void"] { Vec::new() } else { list };
                if list.iter().any(|t| t == "...") {
                    return self.set_status(format!("„{name}“ hat variable Argumente (...) – nicht änderbar"));
                }
                if list.iter().any(|t| t.contains('=')) {
                    return self
                        .set_status(format!("„{name}“ hat Parameter mit Vorgabewerten – Signatur bitte von Hand"));
                }
                if list.is_empty() && place.parts.is_empty() {
                    return self.set_status(format!("„{name}“ hat eine Deklaration ohne Parameterliste `()` – bitte erst `(void)` oder die Parameter eintragen"));
                }
                let is_def = definition_body(rope, Lang::from_path(&path), place.close).is_some();
                match &params {
                    Some(p) if p.len() != list.len() => {
                        return self.set_status(format!("Die Deklarationen von „{name}“ passen nicht zusammen"));
                    }
                    _ if is_def || params.is_none() => params = Some(list),
                    _ => {}
                }
            }
            entry.places.push(place);
        }
        let Some(old) = params else {
            return self.set_status(format!("Keine Deklaration von „{name}“ gefunden"));
        };
        for f in files.values() {
            if f.places.iter().any(|p| !p.declaration && p.parts.len() != old.len()) {
                return self.set_status(format!(
                    "Ein Aufruf von „{name}“ hat eine andere Zahl an Argumenten (Makro?) – nicht änderbar"
                ));
            }
        }
        let body = definitions.first().map(|(p, a, b, _)| (p.clone(), *a, *b));
        let rows = old.iter().enumerate().map(|(i, t)| Row { field: TextField::new(t), origin: Some(i) }).collect();
        self.overlay = Overlay::Signature(Box::new(SignatureState { name, rows, selected: 0, old, files, body }));
    }

    pub(crate) fn signature_key(&mut self, k: &KeyEvent) -> bool {
        let Overlay::Signature(st) = &mut self.overlay else { return false };
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let n = st.rows.len();
        match k.code {
            KeyCode::Esc => self.overlay = Overlay::None,
            KeyCode::Enter => self.apply_signature(),
            KeyCode::Up if alt && st.selected > 0 && st.selected < n => {
                st.rows.swap(st.selected, st.selected - 1);
                st.selected -= 1;
            }
            KeyCode::Down if alt && st.selected + 1 < n => {
                st.rows.swap(st.selected, st.selected + 1);
                st.selected += 1;
            }
            KeyCode::Up => st.selected = st.selected.saturating_sub(1),
            KeyCode::Down => st.selected = (st.selected + 1).min(n.saturating_sub(1)),
            KeyCode::Insert if alt => {
                let at = if n == 0 { 0 } else { st.selected + 1 };
                st.rows.insert(at, Row { field: TextField::selected("int neu = 0"), origin: None });
                st.selected = at;
            }
            KeyCode::Delete if alt && n > 0 => {
                st.rows.remove(st.selected);
                st.selected = st.selected.min(st.rows.len().saturating_sub(1));
            }
            _ => {
                if let (Some(fk), Some(r)) = (input::field_key(k), st.rows.get_mut(st.selected)) {
                    r.field.apply(fk);
                }
            }
        }
        true
    }

    /// Enter in the dialog: checks the rows, then changes every place.
    fn apply_signature(&mut self) {
        let Overlay::Signature(st) = &self.overlay else { return };
        let st = (**st).clone();
        let calls = st.files.values().any(|f| f.places.iter().any(|p| !p.declaration));
        // New rows: `decl = value`.
        let mut decls = Vec::new();
        let mut values = Vec::new();
        for (k, r) in st.rows.iter().enumerate() {
            let t = r.field.text.trim().to_string();
            if t.is_empty() {
                return self
                    .set_status(format!("Zeile {} ist leer – Parameter eintragen oder mit Alt+Entf entfernen", k + 1));
            }
            match (r.origin, t.rsplit_once(" = ")) {
                (None, Some((d, v))) => {
                    decls.push(d.trim().to_string());
                    values.push(Some(v.trim().to_string()));
                }
                (None, None) if calls => {
                    return self.set_status(format!(
                        "Neuer Parameter „{t}“ braucht einen Wert für die Aufrufe: Typ Name = Wert"
                    ));
                }
                _ => {
                    decls.push(t);
                    values.push(None);
                }
            }
        }
        let names: Vec<Option<String>> = decls.iter().map(|d| param_name(d)).collect();
        for (i, n) in names.iter().enumerate() {
            if let Some(n) = n {
                if names[..i].contains(&Some(n.clone())) {
                    return self.set_status(format!("Parameter „{n}“ steht zweimal in der Liste"));
                }
            }
        }
        // Removed parameters must be unused in the body; renamed and new ones must not meet a
        // name the body already uses; renamed ones get renamed there.
        let body_text =
            st.body.as_ref().map(|(p, a, b)| st.files[p].rope.slice(*a..*b).to_string()).unwrap_or_default();
        let lang = st.body.as_ref().map_or(Lang::C, |(p, _, _)| Lang::from_path(p));
        let used = |n: &str| !word_hits(&body_text, lang, n).is_empty();
        let mut renames: Vec<(String, String)> = Vec::new();
        for (i, old) in st.old.iter().enumerate() {
            let Some(old_name) = param_name(old) else { continue };
            match st.rows.iter().position(|r| r.origin == Some(i)) {
                None if used(&old_name) => {
                    return self.set_status(format!(
                        "Parameter „{old_name}“ wird im Rumpf noch benutzt – erst dort entfernen"
                    ));
                }
                None => {}
                Some(j) => {
                    if let Some(new_name) = names[j].clone() {
                        if new_name != old_name {
                            if used(&new_name) {
                                return self
                                    .set_status(format!("„{new_name}“ gibt es im Rumpf schon – anderen Namen wählen"));
                            }
                            renames.push((old_name, new_name));
                        }
                    }
                }
            }
        }
        for (r, n) in st.rows.iter().zip(&names) {
            if let (None, Some(n)) = (r.origin, n) {
                if used(n) {
                    return self.set_status(format!(
                        "„{n}“ gibt es im Rumpf schon – anderen Namen für den neuen Parameter wählen"
                    ));
                }
            }
        }
        // Every file must still hold the text the places were found in.
        for (path, f) in &st.files {
            let changed = match f.version {
                Some(v) => self.docs.iter().find(|d| d.doc.path == *path).map(|d| d.doc.version()) != Some(v),
                None => self.text_of(path).map(|t| t.0) != Some(f.rope.clone()),
            };
            if changed {
                return self.set_error("Datei wurde inzwischen geändert – bitte nochmals");
            }
        }
        let list = if decls.is_empty() { "void".to_string() } else { decls.join(", ") };
        let mut edits: Vec<FileEdits> = Vec::new();
        let (mut dropped, mut reordered, mut count) = (0, 0, 0);
        for (path, f) in &st.files {
            let mut eds: Vec<Ed> = Vec::new();
            for p in &f.places {
                count += 1;
                if p.declaration {
                    eds.push(Ed { from: p.open + 1, to: p.close, kind: EdKind::Text(list.clone()) });
                    continue;
                }
                let effect = |i: usize| side_effect(&f.rope.slice(p.parts[i].0..p.parts[i].1).to_string());
                dropped +=
                    (0..p.parts.len()).filter(|i| !st.rows.iter().any(|r| r.origin == Some(*i)) && effect(*i)).count();
                let kept: Vec<usize> = st.rows.iter().filter_map(|r| r.origin).collect();
                if kept.windows(2).any(|w| w[0] > w[1]) && kept.iter().filter(|&&i| effect(i)).count() > 1 {
                    reordered += 1;
                }
                eds.push(Ed { from: p.open + 1, to: p.close, kind: EdKind::Call(p.parts.clone()) });
            }
            if let Some((bp, a, b)) = &st.body {
                if bp == path {
                    let text = f.rope.slice(*a..*b).to_string();
                    let body_rope = Rope::from_str(&text);
                    for (old, new) in &renames {
                        for (line, col) in word_hits(&text, Lang::from_path(path), old) {
                            let start = *a + body_rope.line_to_char(line) + col;
                            // `p.a`, `p->a`: a member, not the parameter.
                            let before = f.rope.slice(*a..start).to_string();
                            let before = before.trim_end();
                            if before.ends_with('.') || before.ends_with("->") {
                                continue;
                            }
                            eds.push(Ed {
                                from: start,
                                to: start + old.chars().count(),
                                kind: EdKind::Text(new.clone()),
                            });
                        }
                    }
                }
            }
            let args = |parts: &[String]| {
                st.rows
                    .iter()
                    .zip(&values)
                    .map(|(r, v)| match (r.origin, v) {
                        (Some(i), _) => parts[i].clone(),
                        (None, v) => v.clone().unwrap_or_default(),
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let Ok(top) = render_top(&f.rope, &eds, &args) else {
                return self.set_error("Stellen überschneiden sich – Signatur bitte von Hand");
            };
            let enc = self.lsp.enc_of(path);
            let lsp = |a: usize, b: usize| (to_lsp_in(&f.rope, a, enc), to_lsp_in(&f.rope, b, enc));
            edits.push((path.clone(), top.into_iter().map(|(a, b, t)| (lsp(a, b), t)).collect()));
        }
        self.overlay = Overlay::None;
        let mut warn = String::new();
        if dropped > 0 {
            warn.push_str(&format!(" – Achtung: {dropped} weggefallene Argumente hatten Nebenwirkungen"));
        }
        if reordered > 0 {
            warn.push_str(&format!(" – Achtung: {reordered} Aufrufe mit Nebenwirkungen in neuer Reihenfolge"));
        }
        match self.apply_workspace_edit(&edits) {
            Ok(_) => self.set_status(format!("Signatur von „{}“ geändert ({count} Stellen){warn}", st.name)),
            Err(e) => self.set_error(e),
        }
    }

    pub(crate) fn signature_rows(st: &SignatureState) -> Vec<(String, &TextField)> {
        st.rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let mark = if i == st.selected { '▶' } else { ' ' };
                let new = if r.origin.is_none() { "neu" } else { "   " };
                (format!("{mark} {:>2} {new} ", i + 1), &r.field)
            })
            .collect()
    }
}

/// The body `{…}` right after the parameter list closing at `close`, if any.
pub(crate) fn definition_body(rope: &Rope, lang: Lang, close: usize) -> Option<(usize, usize)> {
    let mut p = close + 1;
    while p < rope.len_chars() && rope.char(p).is_whitespace() {
        p += 1;
    }
    if p >= rope.len_chars() || rope.char(p) != '{' {
        return None;
    }
    let list = myde_core::brackets::scan(rope, lang);
    let i = list.iter().position(|t| t.0 == p)?;
    let mut depth = 0usize;
    for &(q, c) in &list[i..] {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((p, q + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// One change of a Change Signature: replace `from..to` by a text, or rebuild a call's
/// argument list from its argument ranges.
struct Ed {
    from: usize,
    to: usize,
    kind: EdKind,
}

enum EdKind {
    Text(String),
    Call(Vec<(usize, usize)>),
}

/// The text of `from..to` with the edits inside it applied (nested ones first); `Err` when two
/// edits overlap without one containing the other.
fn render(rope: &Rope, eds: &[Ed], from: usize, to: usize, args: &dyn Fn(&[String]) -> String) -> Result<String, ()> {
    // An argument that is just a renamed name: the rename covers it exactly.
    if let Some(t) = eds.iter().find_map(|e| match &e.kind {
        EdKind::Text(t) if (e.from, e.to) == (from, to) => Some(t),
        _ => None,
    }) {
        return Ok(t.clone());
    }
    let mut out = String::new();
    let mut at = from;
    for e in top_level(eds, from, to)? {
        out.push_str(&rope.slice(at..e.from).to_string());
        out.push_str(&edit_text(rope, eds, e, args)?);
        at = e.to;
    }
    out.push_str(&rope.slice(at..to).to_string());
    Ok(out)
}

fn edit_text(rope: &Rope, eds: &[Ed], e: &Ed, args: &dyn Fn(&[String]) -> String) -> Result<String, ()> {
    match &e.kind {
        EdKind::Text(t) => Ok(t.clone()),
        EdKind::Call(parts) => {
            let texts: Result<Vec<String>, ()> = parts.iter().map(|&(a, b)| render(rope, eds, a, b, args)).collect();
            Ok(args(&texts?))
        }
    }
}

/// The edits inside `from..to` that no other edit inside it contains, by position.
fn top_level(eds: &[Ed], from: usize, to: usize) -> Result<Vec<&Ed>, ()> {
    let inside: Vec<&Ed> =
        eds.iter().filter(|e| from <= e.from && e.to <= to && (e.from, e.to) != (from, to)).collect();
    let mut top: Vec<&Ed> = inside
        .iter()
        .copied()
        .filter(|e| {
            !inside
                .iter()
                .any(|o| !std::ptr::eq(*o, *e) && o.from <= e.from && e.to <= o.to && (o.from, o.to) != (e.from, e.to))
        })
        .collect();
    // Same range: the call first (a rename of its only argument applies inside it).
    top.sort_by_key(|e| (e.from, e.to, matches!(e.kind, EdKind::Text(_))));
    top.dedup_by_key(|e| (e.from, e.to));
    if top.windows(2).any(|w| w[1].from < w[0].to) {
        return Err(());
    }
    Ok(top)
}

/// The file's outermost edits with their new text.
fn render_top(rope: &Rope, eds: &[Ed], args: &dyn Fn(&[String]) -> String) -> Result<Vec<(usize, usize, String)>, ()> {
    top_level(eds, 0, rope.len_chars() + 1)?
        .into_iter()
        .map(|e| Ok((e.from, e.to, edit_text(rope, eds, e, args)?)))
        .collect()
}
