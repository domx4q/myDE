//! Code completion popup (impl App) and its filter.

use crate::actions;
use crate::app::App;
#[cfg(feature = "lsp")]
use crate::lsp::Pending;
use myde_core::lexer::Tok;
use myde_core::template;
use myde_core::text::{indent_of, is_word_char, line_start, line_string};
#[cfg(feature = "lsp")]
use myde_core::textpos::to_lsp_in;
use myde_core::textpos::{CompletionItem, Signature, edits_to_changes_in, from_lsp_in, strip_snippet};
use myde_core::{Change, Edit, Selection, Selections, Transaction};
#[cfg(feature = "lsp")]
use myde_lsp::protocol::{parse_completion, parse_signature_help, path_to_uri, pos_json};
#[cfg(feature = "lsp")]
use myde_lsp::serde_json::{Value, json};
use myde_tui::popups::TEMPLATE_KIND;
use std::path::PathBuf;

pub struct CompletionState {
    pub doc: PathBuf,
    /// Start of the word being completed.
    pub anchor: usize,
    pub items: Vec<CompletionItem>,
    pub shown: Vec<usize>,
    pub selected: usize,
    pub waiting: Option<u64>,
    pub incomplete: bool,
    /// Items without a language server (Spec 15.2): a word typed in full closes the popup.
    pub serverless: bool,
}

fn is_word_start(s: &[char], i: usize) -> bool {
    i == 0 || s[i - 1] == '_' || (s[i].is_uppercase() && s[i - 1].is_lowercase())
}

/// Pattern chars match consecutively or at word starts (`gl` → `get_line`, `gLC` → `getLineCount`).
fn humps(pattern: &[char], s: &[char]) -> bool {
    let (mut i, mut j) = (0, 0);
    while i < pattern.len() {
        let p = pattern[i].to_ascii_lowercase();
        if j < s.len() && s[j].to_ascii_lowercase() == p && (i > 0 || is_word_start(s, j)) {
            i += 1;
            j += 1;
            continue;
        }
        match (j..s.len()).find(|&k| is_word_start(s, k) && s[k].to_ascii_lowercase() == p) {
            Some(k) => {
                i += 1;
                j = k + 1;
            }
            None => return false,
        }
    }
    true
}

/// What the typed word is compared with: `$`, `#`, `?.` before a name (JavaScript, TypeScript) are
/// never part of the word.
fn filter_name(it: &CompletionItem) -> &str {
    let name = it.filter.trim_start_matches(['$', '#', '?', '.']);
    if name.is_empty() { &it.filter } else { name }
}

pub fn filter(items: &[CompletionItem], prefix: &str) -> Vec<usize> {
    let lower = prefix.to_lowercase();
    let pattern: Vec<char> = prefix.chars().collect();
    let mut scored: Vec<(u8, &str, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            let name = filter_name(it);
            let rank = if name == prefix {
                0
            } else if name.starts_with(prefix) {
                1
            } else if name.to_lowercase().starts_with(&lower) {
                2
            } else if humps(&pattern, &name.chars().collect::<Vec<_>>()) {
                3
            } else {
                return None;
            };
            Some((rank, it.sort.as_str(), i))
        })
        .collect();
    scored.sort();
    scored.into_iter().take(200).map(|x| x.2).collect()
}

pub struct SignatureState {
    pub doc: PathBuf,
    pub line: usize,
    pub sig: Option<Signature>,
    pub waiting: Option<u64>,
}

impl App {
    fn word_start_before_caret(&self) -> Option<(PathBuf, usize, usize)> {
        let dv = self.active_doc()?;
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let mut start = head;
        while start > 0 && is_word_char(rope.char(start - 1)) {
            start -= 1;
        }
        Some((dv.doc.path.clone(), start, head))
    }

    pub(crate) fn caret_in_comment_or_string(&mut self) -> bool {
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return false };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let line = rope.char_to_line(head);
        let col = head - line_start(rope, line);
        let spans = dv.hl.line_spans(rope, line);
        spans.iter().any(|s| matches!(s.tok, Tok::Comment | Tok::String) && s.start < col && col <= s.end)
    }

    pub fn request_completion(&mut self, trigger: Option<char>, explicit: bool) {
        let Some((doc, word_start, head)) = self.word_start_before_caret() else { return };
        let anchor = if trigger.is_some() { head } else { word_start };
        // Templates complete words, never members after `.`/`->`/`::` or include paths.
        let templates = if trigger.is_none() { self.template_items() } else { Vec::new() };
        #[cfg(feature = "lsp")]
        let waiting = {
            self.lsp.sync(&self.docs);
            let rope = self.docs[self.active].doc.rope();
            let context = match trigger {
                Some(c) => json!({"triggerKind": 2, "triggerCharacter": c.to_string()}),
                None => json!({"triggerKind": 1}),
            };
            let pos = to_lsp_in(rope, head, self.lsp.enc_of(&doc));
            let params =
                json!({"textDocument": {"uri": path_to_uri(&doc)}, "position": pos_json(pos), "context": context});
            self.lsp.request("textDocument/completion", params, Pending::Completion)
        };
        #[cfg(not(feature = "lsp"))]
        let waiting: Option<u64> = None;
        #[cfg(feature = "lsp")]
        let templates = if waiting.is_none() && trigger.is_none() {
            let more = self.offline_completion(word_start, &templates, explicit);
            templates.into_iter().chain(more).collect()
        } else {
            templates
        };
        if waiting.is_none() && templates.is_empty() {
            if explicit {
                self.set_status(format!("{} – keine Vorschläge", self.not_ready()));
            }
            return;
        }
        self.completion = Some(CompletionState {
            doc,
            anchor,
            items: templates,
            shown: Vec::new(),
            selected: 0,
            waiting,
            incomplete: false,
            serverless: waiting.is_none(),
        });
        self.refilter_completion();
        if explicit && waiting.is_none() && self.completion.is_none() {
            self.set_status(format!("{} – keine Vorschläge", self.not_ready()));
        }
    }

    #[cfg(feature = "lsp")]
    pub(crate) fn on_completion(&mut self, id: u64, result: Value) {
        let linked = self.in_template();
        let Some(c) = &mut self.completion else { return };
        if c.waiting != Some(id) {
            return;
        }
        c.waiting = None;
        // Template entries were added when the request started; keep them after the server's items.
        let templates: Vec<CompletionItem> = c.items.drain(..).filter(|it| it.kind == TEMPLATE_KIND).collect();
        (c.items, c.incomplete) = parse_completion(&result);
        // In linked fields the same text goes to every caret: no place for edits elsewhere.
        c.items.retain(|it| !linked || it.extra.is_empty());
        c.items.extend(templates);
        self.refilter_completion();
    }

    /// Text between the popup's anchor and the caret, if the popup still belongs there.
    fn completion_prefix(&self) -> Option<String> {
        let dv = self.docs.get(self.active)?;
        let c = self.completion.as_ref()?;
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        if dv.doc.path != c.doc || c.anchor > head || rope.char_to_line(c.anchor) != rope.char_to_line(head) {
            return None;
        }
        let prefix = rope.slice(c.anchor..head).to_string();
        // Include paths may contain `/`, `.` and `-` (`sys/types.h`).
        let include = line_string(rope, rope.char_to_line(head)).trim_start().starts_with("#include");
        let allowed = |ch: char| is_word_char(ch) || (include && matches!(ch, '/' | '.' | '-'));
        prefix.chars().all(allowed).then_some(prefix)
    }

    /// Re-filters with the text between anchor and caret; closes when the caret left the word.
    pub fn refilter_completion(&mut self) {
        let Some(prefix) = self.completion_prefix() else {
            self.completion = None;
            return;
        };
        let Some(c) = &mut self.completion else { return };
        c.shown = filter(&c.items, &prefix);
        c.selected = 0;
        // Only the word as typed (`else`): Enter makes the new line instead of picking it.
        let typed_in_full = c.serverless
            && matches!(c.shown[..], [i] if c.items[i].label == prefix && c.items[i].kind != TEMPLATE_KIND);
        if (c.shown.is_empty() || typed_in_full) && c.waiting.is_none() && !c.incomplete {
            self.completion = None;
        }
    }

    /// The server's range start `pos` is the start of the word being completed.
    fn starts_word(&self, c: &CompletionState, pos: myde_core::textpos::LspPos) -> bool {
        self.active_doc().is_some_and(|d| from_lsp_in(d.doc.rope(), pos, self.lsp.enc_of(&c.doc)) == c.anchor)
    }

    /// The character behind the text an accepted entry replaces.
    fn char_after_completion(&self, replace: bool) -> Option<char> {
        let doc = &self.active_doc()?.doc;
        doc.rope().chars_at(doc.sels().primary().head).find(|&c| !replace || !is_word_char(c))
    }

    pub fn accept_completion(&mut self, replace: bool) -> bool {
        // The caret may have moved without an action (mouse, paste): re-check before editing.
        let Some(prefix) = self.completion_prefix() else {
            self.completion = None;
            return false;
        };
        let Some(c) = self.completion.take() else { return false };
        let Some(&idx) = c.shown.get(c.selected) else { return false };
        let item = c.items[idx].clone();
        if item.kind == TEMPLATE_KIND {
            return self.expand_template(&item.text, c.anchor);
        }
        // The first entry is the word as typed (the shell's `do`, `else`): Enter makes the new line.
        if !replace && c.selected == 0 && item.text == prefix && item.range.is_none_or(|r| self.starts_word(&c, r.0)) {
            return false;
        }
        // Later lines of a multi-line item (clangd's `while`, `if` …) follow the caret line.
        let raw = match self.active_doc() {
            Some(dv) if item.text.contains('\n') => {
                let rope = dv.doc.rope();
                let indent = indent_of(rope, rope.char_to_line(dv.doc.sels().primary().head));
                template::indent_snippet(
                    &item.text,
                    &indent,
                    template::unit_at(&indent, &self.doc_settings().indent_unit),
                )
            }
            _ => item.text.clone(),
        };
        let (text, caret) = if item.snippet { strip_snippet(&raw) } else { (raw.clone(), raw.chars().count()) };
        // A call whose brackets are already there (`|(3)`) gets only its name, the caret goes into them.
        let name = text.find('(').filter(|&i| i > 0 && text.ends_with(')')).map(|i| text[..i].to_string());
        let (text, caret) = match name.filter(|_| self.char_after_completion(replace) == Some('(')) {
            Some(name) => (name.clone(), name.chars().count() + 1),
            None => (text, caret),
        };
        let opens_call = caret > text.chars().count() || text.chars().nth(caret.wrapping_sub(1)) == Some('(');
        // In a linked template field every caret gets the same replacement.
        let linked = self.in_template();
        let enc = self.lsp.enc_of(&c.doc);
        actions::edit_op(self, |d, _| {
            let rope = d.rope();
            let head = d.sels().primary().head;
            // The server's range may start before the word (`#include <sys/…`), but never on
            // another line; in linked fields not before the word (it would reach the next field).
            let earliest = if linked { c.anchor } else { line_start(rope, rope.char_to_line(head)) };
            let start =
                item.range.map(|r| from_lsp_in(rope, r.0, enc)).filter(|&s| earliest <= s && s <= head).unwrap_or_else(
                    || {
                        // `$name`, `#name` without a range: the sign before the word is typed already.
                        let sign = text.chars().next().filter(|s| matches!(s, '$' | '#'));
                        let typed = earliest < c.anchor && sign == Some(rope.char(c.anchor - 1));
                        c.anchor - usize::from(typed)
                    },
                );
            let mut end = head;
            if replace {
                while end < rope.len_chars() && is_word_char(rope.char(end)) {
                    end += 1;
                }
            }
            let (back, fwd) = (head - start, end - head);
            let word = rope.slice(start..head);
            // Likewise at several carets when all stand behind the same word.
            let same = |s: &Selection| s.is_empty() && s.head >= back && rope.slice(s.head - back..s.head) == word;
            let linked = linked || d.sels().ranges().iter().all(same);
            let heads: Vec<usize> =
                if linked { d.sels().ranges().iter().map(|s| s.head).collect() } else { vec![head] };
            let n = text.chars().count() as isize;
            // Made for the text before the last letters were typed: before the word that is the same.
            let mut changes = edits_to_changes_in(rope, &item.extra, enc)?;
            let grown = |c: &Change| c.text.chars().count() as isize - (c.to - c.from) as isize;
            let mut delta: isize = changes.iter().filter(|c| c.to <= start).map(grown).sum();
            let mut sels = Vec::new();
            for h in heads {
                let (from, to) = (h.saturating_sub(back), (h + fwd).min(rope.len_chars()));
                sels.push(Selection::caret((from as isize + delta) as usize + caret));
                delta += n - (to - from) as isize;
                changes.push(Change { from, to, text: text.clone() });
            }
            changes.sort_by_key(|c| c.from);
            if changes.windows(2).any(|w| w[1].from < w[0].to) {
                return None;
            }
            let primary = if linked { d.sels().primary_index() } else { 0 };
            Some(Edit::new(Transaction::new(rope, changes), Selections::new(sels, primary)))
        });
        if opens_call {
            self.request_signature();
        }
        true
    }

    /// Completion and parameter-info reactions to a typed character.
    pub fn after_typed(&mut self, c: char) {
        let Some(dv) = self.active_doc() else { return };
        if dv.rename.is_some() {
            // A new name is typed, not code: Enter must commit the rename, not pick an entry.
            self.completion = None;
            return;
        }
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let prev = head.checked_sub(2).map(|i| rope.char(i));
        let line_text = rope.slice(line_start(rope, rope.char_to_line(head))..head).to_string();
        let include = line_text.trim_start().starts_with("#include");
        let trigger = c == '.'
            || (c == '>' && prev == Some('-'))
            || (c == ':' && prev == Some(':'))
            || (include && (c == '<' || c == '"'));
        // Include paths are lexed as strings, but completing them is wanted.
        let in_text = !include && self.caret_in_comment_or_string();
        if is_word_char(c) || (include && self.completion.is_some() && matches!(c, '/' | '.' | '-')) {
            if in_text {
                self.completion = None;
            } else if self.completion.as_ref().is_some_and(|c| c.incomplete) || self.completion.is_none() {
                self.request_completion(None, false);
            } else {
                self.refilter_completion();
            }
        } else if trigger && !in_text {
            self.request_completion(Some(c), false);
        } else {
            self.completion = None;
        }
        if c == '(' || c == ',' {
            self.request_signature();
        } else if c == ')' {
            self.signature = None;
        }
    }

    /// Without a language server there is no parameter info.
    #[cfg(not(feature = "lsp"))]
    pub fn request_signature(&mut self) {}

    #[cfg(feature = "lsp")]
    pub fn request_signature(&mut self) {
        let Some(dv) = self.active_doc() else { return };
        let doc = dv.doc.path.clone();
        let head = dv.doc.sels().primary().head;
        let line = dv.doc.rope().char_to_line(head);
        let pos = to_lsp_in(dv.doc.rope(), head, self.lsp.enc_of(&doc));
        self.lsp.sync(&self.docs);
        let params = json!({"textDocument": {"uri": path_to_uri(&doc)}, "position": pos_json(pos)});
        if let Some(id) = self.lsp.request("textDocument/signatureHelp", params, Pending::Signature) {
            let sig = self.signature.take().filter(|s| s.doc == doc && s.line == line).and_then(|s| s.sig);
            self.signature = Some(SignatureState { doc, line, sig, waiting: Some(id) });
        } else {
            let sig = self.offline_signature();
            self.signature = sig.map(|sig| SignatureState { doc, line, sig: Some(sig), waiting: None });
        }
    }

    /// Popups waiting for an answer that will never come (the server crashed or restarted, or the
    /// question was forgotten) take it as empty: otherwise they wait for good and typing on only
    /// filters the old list instead of asking again.
    #[cfg(feature = "lsp")]
    pub(crate) fn drop_lost_requests(&mut self) {
        if let Some(id) = self.completion.as_ref().and_then(|c| c.waiting).filter(|&id| !self.lsp.is_pending(id)) {
            self.on_completion(id, Value::Null);
        }
        if let Some(id) = self.signature.as_ref().and_then(|s| s.waiting).filter(|&id| !self.lsp.is_pending(id)) {
            self.on_signature(id, Value::Null);
        }
    }

    #[cfg(feature = "lsp")]
    pub(crate) fn on_signature(&mut self, id: u64, result: Value) {
        let Some(s) = &mut self.signature else { return };
        if s.waiting != Some(id) {
            return;
        }
        s.waiting = None;
        s.sig = parse_signature_help(&result);
        if s.sig.is_none() {
            self.signature = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, sort: &str) -> CompletionItem {
        CompletionItem {
            label: label.into(),
            detail: String::new(),
            kind: 3,
            filter: label.into(),
            sort: sort.into(),
            text: label.into(),
            snippet: false,
            range: None,
            extra: Vec::new(),
        }
    }

    fn names(items: &[CompletionItem], idx: Vec<usize>) -> Vec<&str> {
        idx.into_iter().map(|i| items[i].label.as_str()).collect()
    }

    #[test]
    fn filter_ranks_case_prefix_then_word_starts() {
        let items = vec![
            item("Print", "1"),
            item("printf", "3"),
            item("print_point", "2"),
            item("sprintf", "0"),
            item("get_line", "4"),
        ];
        assert_eq!(names(&items, filter(&items, "pri")), vec!["print_point", "printf", "Print"]);
        assert_eq!(names(&items, filter(&items, "pp")), vec!["print_point"]);
        assert_eq!(names(&items, filter(&items, "gl")), vec!["get_line"]);
        assert_eq!(filter(&items, "").len(), 5);
        assert!(filter(&items, "zz").is_empty());
    }

    #[test]
    fn camel_humps() {
        let items = vec![item("getLineCount", "1"), item("gallery", "2")];
        assert_eq!(names(&items, filter(&items, "gLC")), vec!["getLineCount"]);
        assert_eq!(names(&items, filter(&items, "glc")), vec!["getLineCount"]);
    }

    #[test]
    fn exact_match_comes_first() {
        let items = vec![item("main_loop", "1"), item("main", "~")];
        assert_eq!(names(&items, filter(&items, "main")), vec!["main", "main_loop"]);
    }
}
