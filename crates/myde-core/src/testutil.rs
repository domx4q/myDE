//! Test helpers: `|` caret, `«…»` forward selection, `»…«` backward selection.

use crate::selection::{Selection, Selections};
use ropey::Rope;

pub fn parse(marked: &str) -> (String, Selections) {
    let mut text = String::new();
    let mut sels = Vec::new();
    let mut open: Option<(char, usize)> = None;
    let mut n = 0usize;
    for c in marked.chars() {
        match c {
            '|' => sels.push(Selection::caret(n)),
            '«' | '»' => match open.take() {
                None => open = Some((c, n)),
                Some(('«', start)) => sels.push(Selection::new(start, n)),
                Some((_, start)) => sels.push(Selection::new(n, start)),
            },
            _ => {
                text.push(c);
                n += 1;
            }
        }
    }
    assert!(open.is_none(), "unclosed selection marker in {marked:?}");
    if sels.is_empty() {
        sels.push(Selection::caret(0));
    }
    let primary = sels.len() - 1;
    (text, Selections::new(sels, primary))
}

pub fn render(rope: &Rope, sels: &Selections) -> String {
    // (pos, rank, marker): closing markers sort before carets before opening markers.
    let mut marks: Vec<(usize, u8, &str)> = Vec::new();
    for s in sels.ranges() {
        if s.is_empty() {
            marks.push((s.head, 1, "|"));
        } else if s.is_backward() {
            marks.push((s.head, 2, "»"));
            marks.push((s.anchor, 0, "«"));
        } else {
            marks.push((s.anchor, 2, "«"));
            marks.push((s.head, 0, "»"));
        }
    }
    marks.sort_by_key(|m| (m.0, m.1));
    let mut out = String::new();
    let mut mi = 0;
    for (i, c) in rope.chars().enumerate() {
        while mi < marks.len() && marks[mi].0 == i {
            out.push_str(marks[mi].2);
            mi += 1;
        }
        out.push(c);
    }
    for m in &marks[mi..] {
        out.push_str(m.2);
    }
    out
}
use crate::Settings;
use crate::document::{Document, Edit};
use std::path::PathBuf;

pub fn doc(marked: &str) -> Document {
    let (t, s) = parse(marked);
    let mut d = Document::new(PathBuf::from("test.c"), &t);
    d.set_sels(s);
    d
}

/// Like `doc`, as file `name` (its extension picks the language).
pub fn doc_in(name: &str, marked: &str) -> Document {
    let (t, s) = parse(marked);
    let mut d = Document::new(PathBuf::from(name), &t);
    d.set_sels(s);
    d
}

/// Like `run`, as file `name`.
pub fn run_in(name: &str, marked: &str, f: impl Fn(&Document) -> Option<Edit>) -> String {
    let mut d = doc_in(name, marked);
    if let Some(e) = f(&d) {
        d.apply(e).unwrap();
    }
    show(&d)
}

pub fn show(d: &Document) -> String {
    render(d.rope(), d.sels())
}

pub fn st() -> Settings {
    Settings::default()
}

pub fn run(marked: &str, f: impl Fn(&Document) -> Option<Edit>) -> String {
    let mut d = doc(marked);
    if let Some(e) = f(&d) {
        d.apply(e).unwrap();
    }
    show(&d)
}

pub fn run_sels(marked: &str, f: impl Fn(&Document) -> Selections) -> String {
    let mut d = doc(marked);
    let s = f(&d);
    d.set_sels(s);
    show(&d)
}
