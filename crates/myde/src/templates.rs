//! Live templates: the built-in set plus `templates.toml` from the config directory.

use crate::actions;
use crate::app::App;
use crate::completion::CompletionState;
use myde_core::template::{self, Session};
use myde_core::text::{indent_of, is_word_char, line_string};
use myde_core::{Change, Edit, Lang, Selections, Transaction};
use myde_lsp::protocol::CompletionItem;
use myde_tui::popups::TEMPLATE_KIND;
use serde::Deserialize;
use std::path::Path;

const BUILTIN: &str = include_str!("../templates.toml");

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Template {
    pub abbr: String,
    #[serde(default)]
    pub description: String,
    pub text: String,
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    template: Vec<Template>,
}

#[derive(Default)]
pub struct Templates {
    list: Vec<Template>,
}

impl Templates {
    /// Built-in templates plus `templates.toml`; errors are reported, the rest still loads.
    pub fn load(config_dir: &Path) -> (Templates, Option<String>) {
        let mut t = Templates::default();
        let builtin: File = toml::from_str(BUILTIN).expect("built-in templates are valid TOML");
        let mut errors = t.add(builtin.template);
        debug_assert!(errors.is_empty(), "built-in templates: {errors:?}");
        match std::fs::read_to_string(config_dir.join("templates.toml")) {
            Ok(s) => match toml::from_str::<File>(&s) {
                Ok(f) => errors = t.add(f.template),
                Err(e) => errors.push(e.to_string()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => errors.push(e.to_string()),
        }
        let msg = errors.first().map(|e| format!("templates.toml: {e}"));
        (t, msg)
    }

    /// Adds or replaces templates by abbreviation; returns messages for skipped entries.
    fn add(&mut self, list: Vec<Template>) -> Vec<String> {
        let mut errors = Vec::new();
        for tpl in list {
            if tpl.abbr.is_empty() || !tpl.abbr.chars().all(is_word_char) {
                errors.push(format!("ungültiges Kürzel „{}“", tpl.abbr));
                continue;
            }
            if let Err(e) = template::parse(&tpl.text) {
                errors.push(format!("{}: {e}", tpl.abbr));
                continue;
            }
            self.list.retain(|t| t.abbr != tpl.abbr);
            self.list.push(tpl);
        }
        self.list.sort_by(|a, b| a.abbr.cmp(&b.abbr));
        errors
    }

    pub fn get(&self, abbr: &str) -> Option<&Template> {
        self.list.iter().find(|t| t.abbr == abbr)
    }

    pub fn all(&self) -> &[Template] {
        &self.list
    }
}

impl App {
    /// Start and text of the word before the primary caret, if a template may be expanded there:
    /// C file, empty selection, not in a comment, string or `#include` line.
    pub(crate) fn template_prefix(&mut self) -> Option<(usize, String)> {
        let (start, word) = {
            let dv = self.active_doc()?;
            let rope = dv.doc.rope();
            let p = dv.doc.sels().primary();
            if dv.doc.lang != Lang::C || !p.is_empty() {
                return None;
            }
            if line_string(rope, rope.char_to_line(p.head)).trim_start().starts_with("#include") {
                return None;
            }
            let mut start = p.head;
            while start > 0 && is_word_char(rope.char(start - 1)) {
                start -= 1;
            }
            (start, rope.slice(start..p.head).to_string())
        };
        if self.caret_in_comment_or_string() {
            return None;
        }
        Some((start, word))
    }

    /// `ExpandLiveTemplateByTab`: expands the abbreviation right before the caret.
    pub fn expand_template_at_caret(&mut self) -> bool {
        if self.in_template() {
            return false; // Tab moves between fields; no nested templates
        }
        let Some((start, word)) = self.template_prefix() else { return false };
        if self.templates.get(&word).is_none() {
            return false;
        }
        self.completion = None;
        self.expand_template(&word, start)
    }

    /// Replaces `start..caret` with template `abbr` (one undo step) and starts its field session.
    pub fn expand_template(&mut self, abbr: &str, start: usize) -> bool {
        let i = self.active;
        let Some(tpl) = self.templates.get(abbr) else { return false };
        let Some(dv) = self.docs.get(i) else { return false };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let start = start.min(head);
        let indent = indent_of(rope, rope.char_to_line(start));
        let body = template::indent_body(&tpl.text, &indent, &self.settings.indent_unit);
        let Ok(parsed) = template::parse(&body) else { return false };
        let version = dv.doc.version();
        let caret = start + parsed.end.unwrap_or(parsed.text.chars().count());
        let text = parsed.text.clone();
        actions::edit_op(self, |d, _| {
            let tx = Transaction::new(d.rope(), vec![Change { from: start, to: head, text: text.clone() }]);
            Some(Edit::new(tx, Selections::caret(caret)))
        });
        if self.docs[i].doc.version() == version {
            return true; // read-only: edit_op already said so
        }
        // The session's positions already include the expansion: flush it from the change log first.
        self.after_event();
        if let Some(s) = Session::new(&parsed, start) {
            self.docs[i].doc.set_sels(s.selections());
            self.docs[i].template = Some(s);
        }
        true
    }

    /// `NextTemplateVariable` / `PreviousTemplateVariable`. False without a session.
    pub fn template_step(&mut self, forward: bool) -> bool {
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return false };
        let Some(s) = dv.template.as_mut() else { return false };
        if s.step(forward) {
            let sels = s.selections();
            dv.doc.set_sels(sels);
        } else {
            let end = s.end();
            dv.template = None;
            dv.doc.set_sels(Selections::caret(end));
        }
        dv.view.follow = true;
        true
    }

    /// Esc during a session: keep the primary caret, drop the field selections.
    pub fn end_template(&mut self) -> bool {
        let i = self.active;
        let Some(dv) = self.docs.get_mut(i) else { return false };
        if dv.template.take().is_none() {
            return false;
        }
        let head = dv.doc.sels().primary().head;
        dv.doc.set_sels(Selections::caret(head));
        true
    }

    pub fn in_template(&self) -> bool {
        self.active_doc().is_some_and(|dv| dv.template.is_some())
    }

    /// The selection is a field value: the next typed key replaces it.
    pub fn field_selected(&self) -> bool {
        self.active_doc().is_some_and(|dv| {
            let p = dv.doc.sels().primary();
            dv.template.as_ref().is_some_and(|s| !p.is_empty() && s.contains(p.from()) && s.contains(p.to()))
        })
    }

    /// Templates as popup entries, if one may be expanded at the caret.
    pub(crate) fn template_items(&mut self) -> Vec<CompletionItem> {
        // Field values are plain words: offering templates there would let Tab/Enter insert one.
        if self.in_template() || self.template_prefix().is_none() {
            return Vec::new();
        }
        self.templates
            .all()
            .iter()
            .map(|t| CompletionItem {
                label: t.abbr.clone(),
                detail: t.description.clone(),
                kind: TEMPLATE_KIND,
                filter: t.abbr.clone(),
                // After the server's items of the same rank.
                sort: "~".into(),
                text: t.abbr.clone(),
                snippet: false,
                range: None,
            })
            .collect()
    }

    /// `InsertLiveTemplate` (Ctrl+J): popup with the templates matching the word before the caret.
    pub fn show_templates(&mut self) {
        let Some((start, _)) = self.template_prefix() else {
            self.set_status("Vorlagen gibt es nur in C-Code (nicht in Kommentaren und Strings)");
            return;
        };
        let items = self.template_items();
        let doc = self.docs[self.active].doc.path.clone();
        self.completion = Some(CompletionState {
            doc,
            anchor: start,
            items,
            shown: Vec::new(),
            selected: 0,
            waiting: None,
            incomplete: false,
        });
        self.refilter_completion();
        if self.completion.is_none() {
            self.set_status("Keine passende Vorlage");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dir(name: &str, file: Option<&str>) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("myde-tpl-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        if let Some(f) = file {
            std::fs::write(d.join("templates.toml"), f).unwrap();
        }
        d
    }

    const SPEC_LIST: [&str; 19] = [
        "def", "do", "fop", "fori", "forr", "guard", "if", "ife", "inc", "incl", "main", "maina", "mal", "pf", "prog",
        "sf", "st", "sw", "while",
    ];

    #[test]
    fn builtins_parse_and_match_the_spec_list() {
        let (t, err) = Templates::load(&dir("builtin", None));
        assert_eq!(err, None);
        let abbrs: Vec<&str> = t.all().iter().map(|t| t.abbr.as_str()).collect();
        assert_eq!(abbrs, SPEC_LIST);
        for tpl in t.all() {
            assert!(template::parse(&tpl.text).is_ok(), "{}", tpl.abbr);
            assert!(!tpl.description.is_empty(), "{}", tpl.abbr);
        }
        assert_eq!(t.get("pf").unwrap().text, "printf(\"$format:%d\\n$\", $value$);$END$");
        assert!(t.get("fori").unwrap().text.starts_with("for (int $i$"), "leading newline is trimmed");
    }

    #[test]
    fn user_file_replaces_and_adds() {
        let user = "[[template]]\nabbr = \"main\"\ntext = \"int main() {}\"\n\n[[template]]\nabbr = \"hallo\"\ndescription = \"Gruß\"\ntext = \"puts(\\\"Hallo\\\");\"\n";
        let (t, err) = Templates::load(&dir("user", Some(user)));
        assert_eq!(err, None);
        assert_eq!(t.get("main").unwrap().text, "int main() {}");
        assert_eq!(t.get("hallo").unwrap().description, "Gruß");
        assert_eq!(t.all().len(), SPEC_LIST.len() + 1);
    }

    #[test]
    fn invalid_entries_are_skipped_and_reported() {
        let user =
            "[[template]]\nabbr = \"zwei worte\"\ntext = \"x\"\n\n[[template]]\nabbr = \"kaputt\"\ntext = \"a $b\"\n";
        let (t, err) = Templates::load(&dir("invalid", Some(user)));
        let err = err.expect("reported");
        assert!(err.starts_with("templates.toml: "), "{err}");
        assert!(t.get("kaputt").is_none() && t.get("zwei worte").is_none());
        assert_eq!(t.all().len(), SPEC_LIST.len());
    }

    #[test]
    fn broken_toml_keeps_builtins() {
        let (t, err) = Templates::load(&dir("broken", Some("[[template]\nabbr = ")));
        assert!(err.unwrap().starts_with("templates.toml: "));
        assert!(t.get("main").is_some());
    }
}
