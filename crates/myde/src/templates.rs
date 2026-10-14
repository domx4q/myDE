//! Live templates: the built-in set plus `templates.toml` from the config directory.

use myde_core::template;
use myde_core::text::is_word_char;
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
