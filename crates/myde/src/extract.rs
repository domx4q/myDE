//! Extract Function (`Ctrl+Alt+M`, Spec 13.3): the lines are checked at once; then clangd tells,
//! name by name, where each is declared, where it is read or changed, and its type.

use crate::app::App;
use crate::lsp::Pending;
use crate::overlay::Overlay;
use myde_core::extract::{ExtractError, Pass, Region, Var, build, names, region};
use myde_core::template::Session;
use myde_core::textpos::{from_lsp_in, to_lsp_in};
use myde_core::{Edit, Selections, Transaction};
use myde_lsp::protocol::{parse_hover, parse_locations, parse_range, path_to_uri, pos_json};
use myde_lsp::serde_json::{Value, json};
use std::path::PathBuf;

/// The name the new function starts with (a linked field: typing renames definition and call).
const NAME: &str = "neue_funktion";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Definition,
    Highlight,
    Hover,
}

/// What clangd said about one name declared before the lines.
#[derive(Clone, Debug, PartialEq)]
struct Outer {
    name: String,
    ty: String,
    changed: bool,
    needed: bool,
}

/// An Extract Function in progress.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtractFn {
    doc: PathBuf,
    version: u64,
    region: Region,
    names: Vec<(String, Vec<usize>)>,
    /// The name being asked about, the step, and where it is declared.
    index: usize,
    step: Step,
    decl: usize,
    inner: bool,
    changed: bool,
    needed: bool,
    outer: Vec<Outer>,
}

fn message(e: ExtractError) -> &'static str {
    match e {
        ExtractError::OutsideFunction => "Erst Anweisungen in einer Funktion markieren",
        ExtractError::Partial => "Die Auswahl muss ganze Anweisungen umfassen",
        ExtractError::Empty => "Erst Anweisungen markieren",
        ExtractError::Return => "Die Auswahl enthält return – so nicht extrahierbar",
        ExtractError::Goto => "Die Auswahl enthält goto – so nicht extrahierbar",
        ExtractError::Jump => "break/continue ohne ihre Schleife – die Schleife mit markieren",
        ExtractError::Case => "case/default ohne ihr switch – das switch mit markieren",
        ExtractError::Label => {
            "Eine Marke der Auswahl wird per goto von außerhalb angesprungen – so nicht extrahierbar"
        }
        ExtractError::Preprocessor => {
            "Die Auswahl enthält #define/#undef, ein halbes #if oder einen Teil eines Makros – so nicht extrahierbar"
        }
    }
}

impl App {
    /// `ExtractMethod` (Ctrl+Alt+M) on the selected lines.
    pub fn extract_function(&mut self) {
        if !crate::surround::c_like(self) {
            return self.set_status("Funktion extrahieren gibt es nur für C/C++");
        }
        let Some((first, last)) = self.selected_lines() else { return };
        let Some(dv) = self.active_doc() else { return };
        let (rope, lang) = (dv.doc.rope(), dv.doc.lang);
        let r = match region(rope, lang, first, last) {
            Ok(r) => r,
            Err(e) => return self.set_status(message(e)),
        };
        let st = ExtractFn {
            doc: dv.doc.path.clone(),
            version: dv.doc.version(),
            names: names(rope, lang, &r),
            region: r,
            index: 0,
            step: Step::Definition,
            decl: 0,
            inner: false,
            changed: false,
            needed: false,
            outer: Vec::new(),
        };
        self.set_status("Funktion wird extrahiert …");
        self.extract_next(st);
    }

    /// Asks about the current name, or finishes when all are known.
    fn extract_next(&mut self, st: ExtractFn) {
        let Some(at) = st.names.get(st.index).map(|n| n.1[0]) else { return self.extract_finish(st) };
        let Some(dv) = self.active_doc() else { return };
        let enc = self.lsp.enc_of(&st.doc);
        let pos = pos_json(to_lsp_in(dv.doc.rope(), at, enc));
        let doc = json!({"uri": path_to_uri(&st.doc)});
        let method = match st.step {
            Step::Definition => "textDocument/definition",
            Step::Highlight => "textDocument/documentHighlight",
            Step::Hover => "textDocument/hover",
        };
        self.lsp.sync(&self.docs);
        let params = json!({"textDocument": doc, "position": pos});
        if self.lsp.request(method, params, Pending::ExtractFn(Box::new(st))).is_none() {
            self.set_status(self.not_ready());
        }
    }

    pub(crate) fn on_extract_fn(&mut self, result: Result<Value, String>, mut st: ExtractFn) {
        let here = self.active_doc().map(|d| (d.doc.path.clone(), d.doc.version()));
        if here != Some((st.doc.clone(), st.version)) || !matches!(self.overlay, Overlay::None) {
            return self.set_status("Funktion extrahieren abgebrochen – Text oder Datei gewechselt");
        }
        let v = match result {
            Ok(v) => v,
            Err(e) => return self.set_error(format!("Funktion extrahieren nicht möglich: {e}")),
        };
        let enc = self.lsp.enc_of(&st.doc);
        let Some(dv) = self.active_doc() else { return };
        let rope = dv.doc.rope();
        let r = st.region.clone();
        let (name, places) = st.names[st.index].clone();
        let next_name = |mut st: ExtractFn| {
            st.index += 1;
            st.step = Step::Definition;
            st
        };
        match st.step {
            Step::Definition => {
                let found = parse_locations(&v).into_iter().next();
                let decl = found.filter(|(p, _)| *p == st.doc).map(|(_, r)| from_lsp_in(rope, r.0, enc));
                // A macro of this file may use the function's variables unseen.
                if let Some(d) = decl {
                    if myde_core::text::line_string(rope, rope.char_to_line(d)).trim_start().starts_with('#') {
                        let body = myde_core::text::line_string(rope, rope.char_to_line(d));
                        let function = rope.slice(r.fn_start..r.from).to_string();
                        let words = |t: &str| {
                            t.split(|c: char| !myde_core::text::is_word_char(c))
                                .filter(|w| !w.is_empty())
                                .map(String::from)
                                .collect::<Vec<_>>()
                        };
                        let known = words(&function);
                        if words(&body).iter().any(|w| *w != name && w != "define" && known.contains(w)) {
                            return self.set_status(format!(
                                "Makro „{name}“ benutzt Variablen der Funktion – nicht extrahierbar"
                            ));
                        }
                    }
                }
                match decl {
                    // Declared in the function: before the lines (or a parameter), or inside them.
                    Some(d) if r.fn_start <= d && d < r.from => {
                        (st.decl, st.inner, st.step) = (d, false, Step::Highlight);
                    }
                    Some(d) if r.from <= d && d < r.to => {
                        (st.decl, st.inner, st.step) = (d, true, Step::Highlight);
                    }
                    _ => st = next_name(st),
                }
                self.extract_next(st);
            }
            Step::Highlight => {
                let spots: Vec<(usize, u64)> = v
                    .as_array()
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .filter_map(|h| {
                        Some((from_lsp_in(rope, parse_range(&h["range"])?.0, enc), h["kind"].as_u64().unwrap_or(1)))
                    })
                    .filter(|&(p, _)| p <= r.fn_close)
                    .collect();
                let after = spots.iter().any(|&(p, _)| p >= r.to);
                // Every place of the name in the lines must be this variable (no shadowing).
                if !places.iter().all(|p| spots.iter().any(|s| s.0 == *p)) {
                    return self.set_status(format!(
                        "„{name}“ meint in der Auswahl verschiedene Variablen – bitte umbenennen"
                    ));
                }
                if st.inner {
                    if after {
                        return self.set_status(format!(
                            "„{name}“ wird nach der Auswahl noch gebraucht – Deklaration vor die Auswahl ziehen"
                        ));
                    }
                    st = next_name(st);
                    return self.extract_next(st);
                }
                let address = |p: usize| {
                    let q = (0..p).rev().find(|&q| !rope.char(q).is_whitespace());
                    q.is_some_and(|q| {
                        rope.char(q) == '&'
                            && (q == 0 || rope.char(q - 1) != '&')
                            && myde_core::text::unary_operator(rope, q)
                    })
                };
                st.changed = spots.iter().any(|&(p, k)| r.from <= p && p < r.to && (k != 2 || address(p)));
                // In a loop the next round reads what this one changed, unless declared in the loop.
                st.needed = after || r.loop_start.is_some_and(|l| st.decl < l);
                st.step = Step::Hover;
                self.extract_next(st);
            }
            Step::Hover => {
                let hover = parse_hover(&v).unwrap_or_default();
                // `variable x` or `param x`: types, enumerators … of the function stay there.
                let kind = hover.split_whitespace().next().unwrap_or("").to_string();
                if kind != "variable" && kind != "param" {
                    return self
                        .set_status(format!("„{name}“ ist in der Funktion definiert ({kind}) – nicht extrahierbar"));
                }
                let Some(ty) = hover.lines().find_map(|l| l.strip_prefix("Type: ")).map(|t| t.trim().to_string())
                else {
                    return self.set_status(format!("Typ von „{name}“ unbekannt – nicht extrahierbar"));
                };
                // `size_t (aka unsigned long)`: the name is the type.
                let ty = ty.split(" (aka ").next().unwrap_or(&ty).trim().to_string();
                if ty.contains('(') {
                    return self.set_status(format!("Typ von „{name}“ bitte von Hand ({ty})"));
                }
                // `struct Q` defined in the function is unknown outside it.
                let tag = ["struct ", "union ", "enum "].iter().find_map(|k| ty.strip_prefix(k).map(|t| (k.trim(), t)));
                if let Some((k, t)) = tag {
                    let t = t.split(|c: char| !myde_core::text::is_word_char(c)).next().unwrap_or("");
                    let body = rope.slice(r.fn_open..r.fn_close).to_string();
                    let words: Vec<&str> = body.split_whitespace().collect();
                    let defined = words.windows(3).any(|w| w[0] == k && w[1] == t && w[2].starts_with('{'))
                        || words.windows(2).any(|w| w[0] == k && w[1] == format!("{t}{{"));
                    if defined {
                        return self
                            .set_status(format!("„{name}“ hat einen Typ der Funktion ({ty}) – nicht extrahierbar"));
                    }
                }
                if let Some(i) = ty.find('[') {
                    if !ty[i..].chars().all(|c| c.is_ascii_digit() || c == '[' || c == ']') {
                        return self.set_status(format!("„{name}“ hat eine variable Länge – nicht extrahierbar"));
                    }
                    // As a parameter an array is a pointer: `sizeof` would change.
                    let lines = rope.slice(r.from..r.to).to_string();
                    let sizeof = lines.match_indices("sizeof").any(|(i, _)| {
                        let rest = lines[i + 6..].trim_start().trim_start_matches('(').trim_start();
                        rest.starts_with(name.as_str())
                            && !rest[name.len()..].starts_with(myde_core::text::is_word_char)
                    });
                    if sizeof {
                        return self.set_status(format!("sizeof auf das Array „{name}“ – nicht extrahierbar"));
                    }
                }
                st.outer.push(Outer { name, ty, changed: st.changed, needed: st.needed });
                st = next_name(st);
                self.extract_next(st);
            }
        }
    }

    fn extract_finish(&mut self, st: ExtractFn) {
        // Arrays and C++ references reach the original anyway.
        let output = |o: &Outer| o.changed && o.needed && !o.ty.contains('[') && !o.ty.trim_end().ends_with('&');
        let outputs: Vec<&Outer> = st.outer.iter().filter(|o| output(o)).collect();
        let single = outputs.len() == 1;
        let vars: Vec<Var> = st
            .outer
            .iter()
            .map(|o| {
                let pass = match (output(o), single) {
                    (false, _) => Pass::Value,
                    (true, true) => Pass::Return,
                    (true, false) => Pass::Pointer,
                };
                Var { name: o.name.clone(), ty: o.ty.clone(), pass }
            })
            .collect();
        let unit = self.doc_settings().indent_unit;
        let Some(dv) = self.active_doc() else { return };
        let (changes, places) = build(dv.doc.rope(), dv.doc.lang, &st.region, &vars, NAME, &unit);
        let version = dv.doc.version();
        crate::actions::edit_op(self, |d, _| {
            let tx = Transaction::new(d.rope(), changes.clone());
            Some(Edit::new(tx, Selections::caret(places[1].1)))
        });
        let i = self.active;
        if self.docs[i].doc.version() == version {
            return;
        }
        self.after_event();
        let session = Session::linked(&places, 1);
        self.docs[i].doc.set_sels(session.selections());
        self.docs[i].template = Some(session);
        self.docs[i].view.follow = true;
        self.set_status("Funktion extrahiert – Namen tippen, Enter übernimmt");
    }
}
