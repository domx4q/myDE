//! Live templates: the built-in set plus `templates.toml` from the config directory.

use crate::actions;
use crate::app::App;
use crate::completion::CompletionState;
use myde_core::template::{self, Session};
use myde_core::text::{indent_of, is_word_char, line_string};
use myde_core::textpos::CompletionItem;
use myde_core::{Change, Edit, Selections, Transaction};
use myde_tui::popups::TEMPLATE_KIND;
use serde::Deserialize;
use std::path::Path;

const BUILTIN: &str = include_str!("../templates.toml");

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Template {
    pub abbr: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub text: String,
    /// Language id the template belongs to (`c`, `rust`, `python` …; Spec 11.2).
    #[serde(default = "c_lang")]
    pub lang: String,
    /// `templates.toml`: removes the template `abbr` of `lang` (also the one C++ would take from C).
    #[serde(default)]
    pub disabled: bool,
}

fn c_lang() -> String {
    "c".into()
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    template: Vec<Template>,
}

#[derive(Default)]
pub struct Templates {
    list: Vec<Template>,
    /// `(abbr, lang)` switched off with `disabled = true`.
    off: Vec<(String, String)>,
}

impl Templates {
    /// Built-in templates plus `templates.toml`; errors are reported, the rest still loads.
    pub fn load(config_dir: &Path) -> (Templates, Option<String>) {
        let mut t = Templates::default();
        let builtin: File = toml::from_str(BUILTIN).expect("built-in templates are valid TOML");
        let mut errors = t.add(builtin.template);
        debug_assert!(errors.is_empty(), "built-in templates: {errors:?}");
        match myde_core::fileio::read_text(&config_dir.join("templates.toml"), myde_core::fileio::MAX_EDITABLE) {
            Ok(s) => match toml::from_str::<File>(&s) {
                Ok(f) => errors = t.add(f.template),
                Err(e) => errors.push(crate::config::toml_error(&s, &e)),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => errors.push(e.to_string()),
        }
        let more = match errors.len() {
            0 | 1 => String::new(),
            n => format!(" (und {} weitere)", n - 1),
        };
        let msg = errors.first().map(|e| format!("templates.toml: {e}{more}"));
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
            if tpl.disabled {
                self.list.retain(|t| t.abbr != tpl.abbr || t.lang != tpl.lang);
                self.off.push((tpl.abbr, tpl.lang));
                continue;
            }
            if tpl.text.is_empty() {
                errors.push(format!("{}: text fehlt (abschalten: disabled = true)", tpl.abbr));
                continue;
            }
            if let Err(e) = template::parse(&tpl.text) {
                errors.push(format!("{}: {e}", tpl.abbr));
                continue;
            }
            self.list.retain(|t| t.abbr != tpl.abbr || t.lang != tpl.lang);
            self.off.retain(|(a, l)| *a != tpl.abbr || *l != tpl.lang);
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

    /// The template `abbr` for language `lang` (its id); C++ falls back to C, TypeScript to
    /// JavaScript.
    pub fn get_in(&self, lang: &str, abbr: &str) -> Option<&Template> {
        let own = self.list.iter().find(|t| t.abbr == abbr && t.lang == lang);
        own.or_else(|| {
            let off = self.is_off(abbr, lang);
            self.list.iter().find(|t| !off && t.abbr == abbr && Some(t.lang.as_str()) == parent(lang))
        })
    }

    /// Templates of language `lang`, with those of its parent language it does not replace.
    pub fn all_in<'a>(&'a self, lang: &'a str) -> impl Iterator<Item = &'a Template> {
        self.list.iter().filter(move |t| {
            t.lang == lang
                || (Some(t.lang.as_str()) == parent(lang)
                    && !self.is_off(&t.abbr, lang)
                    && !self.list.iter().any(|o| o.lang == lang && o.abbr == t.abbr))
        })
    }

    /// `abbr` is switched off for `lang` (`disabled = true`).
    fn is_off(&self, abbr: &str, lang: &str) -> bool {
        self.off.iter().any(|(a, l)| a == abbr && l == lang)
    }
}

/// Language whose templates also serve `lang`: the C set fits C++ (loops, ifs, structs), the
/// JavaScript set TypeScript.
fn parent(lang: &str) -> Option<&'static str> {
    match lang {
        "cpp" => Some("c"),
        "typescript" => Some("javascript"),
        _ => None,
    }
}

impl App {
    /// Start and text of the word before the primary caret, if a template may be expanded there:
    /// C file, empty selection, not in a comment, string or `#include`, `package` or `import` line, no
    /// member (`p->x`).
    pub(crate) fn template_prefix(&mut self) -> Option<(usize, String)> {
        let (start, word) = {
            let dv = self.active_doc()?;
            let rope = dv.doc.rope();
            let p = dv.doc.sels().primary();
            if self.templates.all_in(dv.doc.lang.id).next().is_none() || !p.is_empty() {
                return None;
            }
            // Names of files and packages (`package main`) are no abbreviations.
            let line = line_string(rope, rope.char_to_line(p.head));
            if ["#include", "package ", "import "].iter().any(|w| line.trim_start().starts_with(w)) {
                return None;
            }
            let mut start = p.head;
            while start > 0 && is_word_char(rope.char(start - 1)) {
                start -= 1;
            }
            // `p->for` is a member, whatever it is called.
            if crate::completion::after_member_access(rope, start) {
                return None;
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
        let lang = self.docs[self.active].doc.lang.id;
        if self.templates.get_in(lang, &word).is_none() {
            return false;
        }
        self.completion = None;
        self.expand_template(&word, start)
    }

    /// Replaces `start..caret` with template `abbr` (one undo step) and starts its field session.
    pub fn expand_template(&mut self, abbr: &str, start: usize) -> bool {
        let i = self.active;
        let lang = self.docs.get(i).map_or("c", |d| d.doc.lang.id);
        let Some(tpl) = self.templates.get_in(lang, abbr) else { return false };
        let Some(dv) = self.docs.get(i) else { return false };
        let rope = dv.doc.rope();
        let head = dv.doc.sels().primary().head;
        let start = start.min(head);
        let indent = indent_of(rope, rope.char_to_line(start));
        let body =
            template::indent_body(&tpl.text, &indent, template::unit_at(&indent, &self.doc_settings().indent_unit));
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

    /// Templates as popup entries, if one may be expanded at the caret.
    pub(crate) fn template_items(&mut self) -> Vec<CompletionItem> {
        // Field values are plain words: offering templates there would let Tab/Enter insert one.
        if self.in_template() || self.template_prefix().is_none() {
            return Vec::new();
        }
        let lang = self.docs[self.active].doc.lang.id;
        self.templates
            .all_in(lang)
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
                extra: Vec::new(),
            })
            .collect()
    }

    /// `InsertLiveTemplate` (Ctrl+J): popup with the templates matching the word before the caret.
    pub fn show_templates(&mut self) {
        let Some((start, _)) = self.template_prefix() else {
            let name = self.active_doc().map_or("dieser Datei", |d| d.doc.lang.name);
            self.set_status(format!(
                "Keine Vorlagen für {name} hier (nicht in Kommentaren und Strings; eigene: templates.toml mit lang)"
            ));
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
            serverless: false,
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

    const SPEC_LIST: [&str; 68] = [
        "args", "avr", "bclr", "bitarr", "bset", "bsort", "btog", "btst", "cmp", "darr", "date", "def", "dlist", "do",
        "en", "fgl", "fifo", "fn", "fop", "foreach", "fori", "forl", "forr", "fpf", "gc", "gsort", "gtk", "gtk3",
        "gtkb", "guard", "if", "ife", "inc", "incl", "isr", "ldel", "ldelv", "list", "lrev", "main", "maina", "mal",
        "node", "obj", "objt", "pa", "pbin", "pbm", "pbmx", "pf", "phex", "pop", "prog", "push", "pxbm", "qs", "sf",
        "sins", "st", "strins", "sw", "swap", "tern", "tgraf", "tins", "tpr", "vmt", "while",
    ];

    #[test]
    fn builtins_parse_and_match_the_spec_list() {
        let (t, err) = Templates::load(&dir("builtin", None));
        assert_eq!(err, None);
        let abbrs: Vec<&str> = t.all_in("c").map(|t| t.abbr.as_str()).collect();
        assert_eq!(abbrs, SPEC_LIST);
        // C++ gets the C set where it has no own template, TypeScript the JavaScript one.
        assert!(t.get_in("cpp", "main").unwrap().text.contains("iostream"));
        assert!(t.get_in("cpp", "fori").unwrap().text.starts_with("for (int"));
        assert_eq!(t.all_in("cpp").filter(|x| x.abbr == "main").count(), 1, "own main replaces C's");
        assert!(t.get_in("typescript", "cl").is_some());
        assert!(t.get_in("python", "pf").unwrap().text.starts_with("print(f\""));
        assert!(t.get_in("go", "pf").is_some() && t.get_in("rust", "fori").is_some());
        // Shell and SQL (exam topics) have their own sets.
        for (lang, abbr) in [("shellscript", "sh"), ("shellscript", "case"), ("sql", "sel"), ("sql", "ct")] {
            assert!(t.get_in(lang, abbr).is_some(), "{lang} {abbr}");
        }
        for tpl in t.all() {
            assert!(template::parse(&tpl.text).is_ok(), "{}", tpl.abbr);
            assert!(!tpl.description.is_empty(), "{}", tpl.abbr);
        }
        assert_eq!(t.get_in("c", "pf").unwrap().text, "printf(\"$format:%d\\n$\", $value$);$END$");
        assert!(t.get_in("c", "fori").unwrap().text.starts_with("for (int $i$"), "leading newline is trimmed");
    }

    #[test]
    fn user_file_replaces_and_adds() {
        let user = "[[template]]\nabbr = \"main\"\ntext = \"int main() {}\"\n\n[[template]]\nabbr = \"hallo\"\ndescription = \"Gruß\"\ntext = \"puts(\\\"Hallo\\\");\"\n";
        let (t, err) = Templates::load(&dir("user", Some(user)));
        assert_eq!(err, None);
        assert_eq!(t.get_in("c", "main").unwrap().text, "int main() {}");
        assert_eq!(t.get("hallo").unwrap().description, "Gruß");
        assert_eq!(t.all_in("c").count(), SPEC_LIST.len() + 1);
    }

    #[test]
    fn user_file_switches_builtins_off() {
        let user = "[[template]]\nabbr = \"fori\"\ndisabled = true\n\n\
                    [[template]]\nabbr = \"main\"\nlang = \"cpp\"\ndisabled = true\n\n\
                    [[template]]\nabbr = \"sw\"\nlang = \"cpp\"\ndisabled = true\n\n\
                    [[template]]\nabbr = \"gibtsnicht\"\nlang = \"go\"\ndisabled = true\n";
        let (t, err) = Templates::load(&dir("off", Some(user)));
        assert_eq!(err, None, "switching off an unknown one is no mistake");
        assert!(t.get_in("c", "fori").is_none(), "C's fori is gone");
        assert!(t.get_in("cpp", "fori").is_none(), "and C++ no longer borrows it");
        assert!(t.get_in("cpp", "main").is_none(), "C++ has no main then, not even C's");
        assert!(t.get_in("c", "main").is_some());
        assert!(t.get_in("c", "sw").is_some() && t.get_in("cpp", "sw").is_none(), "off for C++ only");
        assert_eq!(t.all_in("c").count(), SPEC_LIST.len() - 1);
        assert!(!t.all_in("cpp").any(|x| x.abbr == "sw" || x.abbr == "fori"));
        assert_eq!(t.get_in("rust", "fori").map(|x| x.lang.as_str()), Some("rust"), "other languages keep theirs");
        // A later entry with text brings it back.
        let again = format!("{user}\n[[template]]\nabbr = \"fori\"\ntext = \"for ($i$;;) {{}}\"\n");
        let (t, err) = Templates::load(&dir("off-again", Some(&again)));
        assert_eq!(err, None);
        assert_eq!(t.get_in("c", "fori").unwrap().text, "for ($i$;;) {}");
        assert!(t.get_in("cpp", "fori").is_some());
    }

    #[test]
    fn an_entry_without_text_is_reported_not_the_whole_file() {
        let user = "[[template]]\nabbr = \"leer\"\n\n[[template]]\nabbr = \"gut\"\ntext = \"x\"\n";
        let (t, err) = Templates::load(&dir("notext", Some(user)));
        assert!(err.unwrap().contains("leer: text fehlt"));
        assert!(t.get_in("c", "leer").is_none() && t.get_in("c", "gut").is_some());
    }

    #[test]
    fn invalid_entries_are_skipped_and_reported() {
        let user =
            "[[template]]\nabbr = \"zwei worte\"\ntext = \"x\"\n\n[[template]]\nabbr = \"kaputt\"\ntext = \"a $b\"\n";
        let (t, err) = Templates::load(&dir("invalid", Some(user)));
        let err = err.expect("reported");
        assert!(err.starts_with("templates.toml: "), "{err}");
        assert!(err.ends_with(" (und 1 weitere)"), "{err}");
        assert!(t.get("kaputt").is_none() && t.get("zwei worte").is_none());
        assert_eq!(t.all_in("c").count(), SPEC_LIST.len());
    }

    #[test]
    fn broken_toml_keeps_builtins() {
        let (t, err) = Templates::load(&dir("broken", Some("[[template]\nabbr = ")));
        assert!(err.unwrap().starts_with("templates.toml: "));
        assert!(t.get("main").is_some());
    }
}
