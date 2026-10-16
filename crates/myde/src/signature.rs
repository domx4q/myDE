//! Change Signature (`Ctrl+F6`, Spec 13.4): clangd and a project scan find the declarations and
//! calls of a function; a dialog edits the parameter list; every place gets the new list.

use crate::app::App;
use crate::lsp::Pending;
use crate::overlay::Overlay;
use myde_core::decl::word_hits;
use myde_core::lexer::Lang;
use myde_core::signature::{call_parens, is_declaration, param_name, parts, side_effect};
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
    /// Argument or parameter texts.
    parts: Vec<String>,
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
            self.set_status("clangd nicht bereit");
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

    /// The text of `path`: its tab, else the file.
    fn text_of(&self, path: &Path) -> Option<(Rope, Option<u64>)> {
        match self.docs.iter().find(|d| d.doc.path == path) {
            Some(d) => Some((d.doc.rope().clone(), Some(d.doc.version()))),
            None => {
                let ok = std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_BYTES);
                let text = ok.then(|| std::fs::read_to_string(path).ok()).flatten()?;
                Some((Rope::from_str(&text), None))
            }
        }
    }

    fn open_signature(&mut self, flow: SigFlow) {
        let name = flow.word.clone();
        // Places by file: clangd's and the project scan's (clangd knows only open files).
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
        let files = project::list_files(&self.root, MAX_FILES).files;
        for rel in files.into_iter().filter(|f| is_c_like(f)) {
            let path = self.root.join(rel);
            let Some(t) = texts.get(&path).cloned().or_else(|| self.text_of(&path)) else { continue };
            let text = t.0.to_string();
            if !text.contains(&name) {
                continue;
            }
            for (line, col) in word_hits(&text, Lang::from_path(&path), &name) {
                at.entry(path.clone()).or_default().push(t.0.line_to_char(line) + col);
            }
            texts.entry(path).or_insert(t);
        }
        // Each place: the name stands there, then `(…)`.
        let mut files: HashMap<PathBuf, FilePlaces> = HashMap::new();
        let mut body = None;
        let mut params: Option<Vec<String>> = None;
        for (path, mut list) in at {
            list.sort();
            list.dedup();
            let (rope, version) = texts[&path].clone();
            let lang = Lang::from_path(&path);
            let mut places = Vec::new();
            for pos in list {
                let n = name.chars().count();
                if word_at(&rope, pos) != (pos, pos + n) || rope.slice(pos..pos + n) != name.as_str() {
                    let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    return self.set_error(format!("{file} wurde geändert – nichts gemacht, bitte nochmals"));
                }
                let Some((open, close)) = call_parens(&rope, lang, pos) else {
                    return self.set_status(format!(
                        "„{name}“ wird ohne Aufruf benutzt (Funktionszeiger) – Signatur bitte von Hand"
                    ));
                };
                let declaration = is_declaration(&rope, lang, pos);
                let texts: Vec<String> =
                    parts(&rope, lang, open, close).into_iter().map(|(a, b)| rope.slice(a..b).to_string()).collect();
                if declaration {
                    let list: Vec<String> = if texts == ["void"] { Vec::new() } else { texts.clone() };
                    if list.iter().any(|t| t == "...") {
                        return self.set_status(format!("„{name}“ hat variable Argumente (...) – nicht änderbar"));
                    }
                    match &params {
                        Some(p) if p.len() != list.len() => {
                            return self.set_status(format!("Die Deklarationen von „{name}“ passen nicht zusammen"));
                        }
                        Some(_) => {}
                        None => params = Some(list.clone()),
                    }
                    // A definition: `{` follows; prefer its parameter texts.
                    if let Some(b) = definition_body(&rope, lang, close) {
                        params = Some(list);
                        body = Some((path.clone(), b.0, b.1));
                    }
                }
                places.push(Place { open, close, declaration, parts: texts });
            }
            files.insert(path, FilePlaces { rope, version, places });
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
        for r in &st.rows {
            let t = r.field.text.trim().to_string();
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
        // Removed parameters must be unused in the body; renamed ones get renamed there.
        let mut renames: Vec<(String, String)> = Vec::new();
        let body_text =
            st.body.as_ref().map(|(p, a, b)| st.files[p].rope.slice(*a..*b).to_string()).unwrap_or_default();
        let lang = st.body.as_ref().map_or(Lang::C, |(p, _, _)| Lang::from_path(p));
        for (i, old) in st.old.iter().enumerate() {
            let Some(old_name) = param_name(old) else { continue };
            match st.rows.iter().position(|r| r.origin == Some(i)) {
                None if !word_hits(&body_text, lang, &old_name).is_empty() => {
                    return self.set_status(format!(
                        "Parameter „{old_name}“ wird im Rumpf noch benutzt – erst dort entfernen"
                    ));
                }
                None => {}
                Some(j) => {
                    if let Some(new_name) = param_name(&decls[j])
                        && new_name != old_name
                    {
                        renames.push((old_name, new_name));
                    }
                }
            }
        }
        // Open tabs must still hold the text the places were found in.
        for (path, f) in &st.files {
            let now = self.docs.iter().find(|d| d.doc.path == *path).map(|d| d.doc.version());
            if f.version.is_some() && now != f.version {
                return self.set_error("Datei wurde inzwischen geändert – bitte nochmals");
            }
        }
        let list = if decls.is_empty() { "void".to_string() } else { decls.join(", ") };
        let mut edits: Vec<FileEdits> = Vec::new();
        let mut dropped = 0;
        let mut count = 0;
        for (path, f) in &st.files {
            let enc = self.lsp.enc_of(path);
            let lsp = |a: usize, b: usize| (to_lsp_in(&f.rope, a, enc), to_lsp_in(&f.rope, b, enc));
            let mut list_edits = Vec::new();
            for p in &f.places {
                let text = if p.declaration {
                    list.clone()
                } else {
                    let args: Vec<String> = st
                        .rows
                        .iter()
                        .zip(&values)
                        .map(|(r, v)| match (r.origin, v) {
                            (Some(i), _) => p.parts[i].clone(),
                            (None, v) => v.clone().unwrap_or_default(),
                        })
                        .collect();
                    dropped += (0..p.parts.len())
                        .filter(|i| !st.rows.iter().any(|r| r.origin == Some(*i)) && side_effect(&p.parts[*i]))
                        .count();
                    args.join(", ")
                };
                list_edits.push((lsp(p.open + 1, p.close), text));
                count += 1;
            }
            if let Some((bp, a, b)) = &st.body
                && bp == path
            {
                let text = f.rope.slice(*a..*b).to_string();
                for (old, new) in &renames {
                    for (line, col) in word_hits(&text, Lang::from_path(path), old) {
                        let start = *a + Rope::from_str(&text).line_to_char(line) + col;
                        list_edits.push((lsp(start, start + old.chars().count()), new.clone()));
                    }
                }
            }
            edits.push((path.clone(), list_edits));
        }
        self.overlay = Overlay::None;
        match self.apply_workspace_edit(&edits) {
            Ok(_) if dropped > 0 => self.set_status(format!(
                "Signatur von „{}“ geändert ({count} Stellen) – Achtung: {dropped} weggefallene Argumente hatten Nebenwirkungen",
                st.name
            )),
            Ok(_) => self.set_status(format!("Signatur von „{}“ geändert ({count} Stellen)", st.name)),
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
fn definition_body(rope: &Rope, lang: Lang, close: usize) -> Option<(usize, usize)> {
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
