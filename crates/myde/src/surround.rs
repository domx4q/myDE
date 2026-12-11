//! Surround With (`Ctrl+Alt+T`, Spec 13.2): the menu and the template session over the new head.

use crate::app::App;
use crate::overlay::{Overlay, PickKind, PickState};
use myde_core::surround::{KINDS, surround};
use myde_core::template::Session;
use myde_core::{Change, Edit, Selections, Transaction};

/// C and C++ only (the other languages have other blocks).
pub(crate) fn c_like(app: &App) -> bool {
    app.active_doc().is_some_and(|d| matches!(d.doc.lang.id, "c" | "cpp"))
}

impl App {
    /// The lines of the selection (the caret line without one); a selection ending at a line
    /// start ends on the line before.
    pub(crate) fn selected_lines(&self) -> Option<(usize, usize)> {
        let dv = self.active_doc()?;
        let rope = dv.doc.rope();
        let s = dv.doc.sels().primary();
        let first = rope.char_to_line(s.from());
        let mut last = rope.char_to_line(s.to());
        if last > first && rope.line_to_char(last) == s.to() {
            last -= 1;
        }
        Some((first, last))
    }

    /// A menu chose positions in document `version`: still the same text?
    pub(crate) fn menu_still_fits(&mut self, (path, version): &(std::path::PathBuf, u64)) -> bool {
        // The same version alone is not enough: a jump (Ctrl+B answer, debugger stop) may have
        // made another file active meanwhile.
        let fits = self.active_doc().is_some_and(|d| d.doc.path == *path && d.doc.version() == *version);
        if !fits {
            self.set_status("Datei wurde inzwischen geändert – bitte nochmals");
        }
        fits
    }

    /// `SurroundWith`: menu for the selected lines (or the caret line).
    pub fn surround_with(&mut self) -> bool {
        if !c_like(self) {
            self.set_status("Umgeben mit gibt es nur für C/C++");
            return true;
        }
        let Some((first, last)) = self.selected_lines() else { return false };
        let Some(dv) = self.active_doc() else { return false };
        let rows = KINDS.iter().enumerate().map(|(i, k)| format!("{}  {}", i + 1, k.1)).collect();
        self.overlay = Overlay::Pick(PickState {
            title: "Umgeben mit".into(),
            rows,
            selected: 0,
            kind: PickKind::Surround(first, last, (dv.doc.path.clone(), dv.doc.version())),
        });
        true
    }

    /// Wraps lines `first..=last` in menu entry `i`; its fields become a template session.
    pub(crate) fn apply_surround(&mut self, first: usize, last: usize, i: usize) {
        let unit = self.doc_settings().indent_unit;
        let Some(dv) = self.docs.get(self.active) else { return };
        if last >= dv.doc.rope().len_lines() {
            return;
        }
        let comment_end = (first..=last).any(|l| myde_core::text::line_string(dv.doc.rope(), l).contains("*/"));
        if KINDS[i].0 == myde_core::surround::Kind::Comment && comment_end {
            self.set_status("Die Zeilen enthalten schon */ – dafür #if 0 nehmen");
            return;
        }
        let (from, to, parsed) = surround(dv.doc.rope(), first, last, KINDS[i].0, &unit);
        let version = dv.doc.version();
        let caret = from + parsed.end.unwrap_or(parsed.text.chars().count());
        let text = parsed.text.clone();
        crate::actions::edit_op(self, |d, _| {
            let tx = Transaction::new(d.rope(), vec![Change { from, to, text: text.clone() }]);
            Some(Edit::new(tx, Selections::caret(caret)))
        });
        let i = self.active;
        if self.docs[i].doc.version() == version {
            return; // read-only: edit_op said so
        }
        // The session's positions already include the edit: flush it from the change log first.
        self.after_event();
        if let Some(s) = Session::new(&parsed, from) {
            self.docs[i].doc.set_sels(s.selections());
            self.docs[i].template = Some(s);
        }
    }
}

impl App {
    /// `Unwrap` (Ctrl+Shift+Entf): menu of the blocks around the caret that can be unwrapped.
    pub fn unwrap_menu(&mut self) -> bool {
        if !c_like(self) {
            self.set_status("Auspacken gibt es nur für C/C++");
            return true;
        }
        let Some(dv) = self.active_doc() else { return false };
        let head = dv.doc.sels().primary().head;
        let opts = myde_core::unwrap::options(dv.doc.rope(), dv.doc.lang, head, &self.doc_settings().indent_unit);
        if opts.is_empty() {
            self.set_status("Hier gibt es nichts auszupacken");
            return true;
        }
        let (rows, changes) = opts.into_iter().unzip();
        let kind = PickKind::Unwrap(changes, (dv.doc.path.clone(), dv.doc.version()));
        self.overlay = Overlay::Pick(PickState { title: "Auspacken".into(), rows, selected: 0, kind });
        true
    }

    pub(crate) fn apply_unwrap(&mut self, ch: Change) {
        let at = ch.from;
        crate::actions::edit_op(self, |d, _| {
            (ch.to <= d.rope().len_chars())
                .then(|| Edit::new(Transaction::new(d.rope(), vec![ch.clone()]), Selections::caret(at)))
        });
    }
}

/// The name a new constant starts with (a linked field: typing renames every place).
const CONSTANT: &str = "WERT";

impl App {
    /// `IntroduceConstant` (Ctrl+Alt+C): `#define WERT <literal>` for the literal at the caret.
    pub fn introduce_constant(&mut self) -> bool {
        if !c_like(self) {
            self.set_status("Konstante einführen gibt es nur für C/C++");
            return true;
        }
        let Some(dv) = self.active_doc() else { return false };
        let (rope, lang, s) = (dv.doc.rope(), dv.doc.lang, dv.doc.sels().primary());
        let Some(lit) = myde_core::constant::literal_at(rope, lang, s.from(), s.to()) else {
            self.set_status("Erst eine Zahl, einen String oder ein Zeichen markieren");
            return true;
        };
        let all = myde_core::constant::occurrences(rope, lang, &rope.slice(lit.0..lit.1).to_string());
        if all.len() < 2 {
            self.apply_constant(vec![lit], lit.0);
            return true;
        }
        let rows = vec!["Nur dieses ersetzen".into(), format!("Alle {} ersetzen", all.len())];
        let kind = PickKind::Constant(vec![vec![lit], all], lit.0, (dv.doc.path.clone(), dv.doc.version()));
        self.overlay = Overlay::Pick(PickState { title: "Konstante einführen".into(), rows, selected: 0, kind });
        true
    }

    /// Replaces `ranges` (sorted, the same literal) by the constant and adds its `#define`; all
    /// names are one field, the one at `caret_at` first.
    pub(crate) fn apply_constant(&mut self, ranges: Vec<(usize, usize)>, caret_at: usize) {
        let Some(dv) = self.docs.get(self.active) else { return };
        let rope = dv.doc.rope();
        let Some(&(a, b)) = ranges.first().filter(|r| r.1 <= rope.len_chars()) else { return };
        let lit = rope.slice(a..b).to_string();
        let at = myde_core::constant::define_at(rope);
        // `-10` keeps its sign where the name stands (`a * -10` → `a * (-10)`).
        let value = if lit.starts_with('-') { format!("({lit})") } else { lit };
        let line = format!("#define {CONSTANT} {value}\n");
        let n = CONSTANT.chars().count();
        // New places: the define's name, then each replacement shifted by what came before it
        // (the define line too, which may also land below a literal).
        let mut places = vec![(0, 0)];
        let (mut shift, mut define) = (0isize, None);
        let mut primary = 0;
        for &(f, t) in &ranges {
            if define.is_none() && f >= at {
                define = Some((at as isize + shift) as usize);
                shift += line.chars().count() as isize;
            }
            let start = (f as isize + shift) as usize;
            if f == caret_at {
                primary = places.len();
            }
            places.push((start, start + n));
            shift += n as isize - (t - f) as isize;
        }
        let d = define.unwrap_or((at as isize + shift) as usize) + 8;
        places[0] = (d, d + n);
        let mut changes = vec![Change { from: at, to: at, text: line }];
        changes.extend(ranges.iter().map(|&(f, t)| Change { from: f, to: t, text: CONSTANT.into() }));
        let version = dv.doc.version();
        crate::actions::edit_op(self, |d, _| {
            let tx = Transaction::new(d.rope(), changes.clone());
            Some(Edit::new(tx, Selections::caret(places[primary].1)))
        });
        let i = self.active;
        if self.docs[i].doc.version() == version {
            return;
        }
        self.after_event();
        let session = Session::linked(&places, primary);
        self.docs[i].doc.set_sels(session.selections());
        self.docs[i].template = Some(session);
        self.docs[i].view.follow = true;
    }
}
