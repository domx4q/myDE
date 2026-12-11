//! Darcula-like colors.

use myde_core::lexer::{Sem, Tok};
use ratatui::style::Color;

#[derive(Clone, Debug)]
pub struct Theme {
    pub bg: Color,
    pub fg: Color,
    pub gutter_fg: Color,
    pub gutter_bg: Color,
    pub current_line: Color,
    pub selection: Color,
    pub secondary_caret: Color,
    pub search_match: Color,
    /// Places of the name at the caret: read, written (Spec 13.1).
    pub usage_read: Color,
    pub usage_write: Color,
    pub search_current: Color,
    pub brace: Color,
    pub keyword: Color,
    pub function: Color,
    pub number: Color,
    pub string: Color,
    pub comment: Color,
    /// Comments with TODO or FIXME.
    pub todo: Color,
    pub preproc: Color,
    pub tab_bg: Color,
    pub tab_active_bg: Color,
    pub tab_fg: Color,
    pub status_bg: Color,
    pub status_fg: Color,
    pub error: Color,
    pub warning: Color,
    pub dialog_bg: Color,
    pub dialog_border: Color,
    pub diff_insert: Color,
    pub diff_delete: Color,
    /// Background of the line where the debugger stopped.
    pub exec_line: Color,
    /// Focus color of a graphical front end (active tab, input fields).
    pub accent: Color,
    /// Git: gutter signs and file names (Spec 11.5).
    pub vcs_added: Color,
    pub vcs_modified: Color,
    pub vcs_deleted: Color,
    pub vcs_untracked: Color,
    pub vcs_conflict: Color,
    /// Struct members, enum constants (language server).
    pub field: Color,
    /// Own types and macros (language server).
    pub type_name: Color,
    pub macro_name: Color,
}

/// The color names `[theme]` in config.toml knows: the fields of [`Theme`], in order.
pub const FIELDS: &[&str] = &[
    "bg",
    "fg",
    "gutter_fg",
    "gutter_bg",
    "current_line",
    "selection",
    "secondary_caret",
    "search_match",
    "usage_read",
    "usage_write",
    "search_current",
    "brace",
    "keyword",
    "function",
    "number",
    "string",
    "comment",
    "todo",
    "preproc",
    "tab_bg",
    "tab_active_bg",
    "tab_fg",
    "status_bg",
    "status_fg",
    "error",
    "warning",
    "dialog_bg",
    "dialog_border",
    "diff_insert",
    "diff_delete",
    "exec_line",
    "accent",
    "vcs_added",
    "vcs_modified",
    "vcs_deleted",
    "vcs_untracked",
    "vcs_conflict",
    "field",
    "type_name",
    "macro_name",
];

/// The 16 terminal colors by name (`[theme] error = "red"`).
const NAMED: &[(&str, Color)] = &[
    ("black", Color::Black),
    ("red", Color::Red),
    ("green", Color::Green),
    ("yellow", Color::Yellow),
    ("blue", Color::Blue),
    ("magenta", Color::Magenta),
    ("cyan", Color::Cyan),
    ("gray", Color::Gray),
    ("darkgray", Color::DarkGray),
    ("lightred", Color::LightRed),
    ("lightgreen", Color::LightGreen),
    ("lightyellow", Color::LightYellow),
    ("lightblue", Color::LightBlue),
    ("lightmagenta", Color::LightMagenta),
    ("lightcyan", Color::LightCyan),
    ("white", Color::White),
];

/// A color as written in config.toml: `#rrggbb`, `#rgb`, a terminal color name or `default`
/// (the terminal's own color); any case.
pub fn parse_color(text: &str) -> Option<Color> {
    let t = text.trim().to_ascii_lowercase();
    if t == "default" || t == "reset" {
        return Some(Color::Reset);
    }
    if let Some(&(_, c)) = NAMED.iter().find(|(n, _)| *n == t) {
        return Some(c);
    }
    let hex = t.strip_prefix('#').filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let digit = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok();
    match hex.len() {
        6 => Some(rgb(
            u8::from_str_radix(&hex[0..2], 16).ok()?,
            u8::from_str_radix(&hex[2..4], 16).ok()?,
            u8::from_str_radix(&hex[4..6], 16).ok()?,
        )),
        3 => Some(rgb(digit(0)? * 17, digit(1)? * 17, digit(2)? * 17)),
        _ => None,
    }
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

impl Theme {
    pub fn darcula() -> Self {
        Self {
            bg: rgb(43, 43, 43),
            fg: rgb(169, 183, 198),
            gutter_fg: rgb(96, 99, 102),
            gutter_bg: rgb(49, 51, 53),
            current_line: rgb(50, 50, 50),
            selection: rgb(33, 66, 131),
            secondary_caret: rgb(187, 187, 187),
            search_match: rgb(50, 89, 61),
            usage_read: rgb(52, 65, 52),
            usage_write: rgb(64, 51, 43),
            search_current: rgb(59, 110, 168),
            brace: rgb(59, 81, 77),
            keyword: rgb(204, 120, 50),
            function: rgb(255, 198, 109),
            number: rgb(104, 151, 187),
            string: rgb(106, 135, 89),
            comment: rgb(128, 128, 128),
            todo: rgb(168, 192, 35),
            preproc: rgb(187, 181, 41),
            tab_bg: rgb(60, 63, 65),
            tab_active_bg: rgb(78, 82, 84),
            tab_fg: rgb(187, 187, 187),
            status_bg: rgb(60, 63, 65),
            status_fg: rgb(187, 187, 187),
            error: rgb(255, 107, 104),
            warning: rgb(190, 145, 23),
            dialog_bg: rgb(60, 63, 65),
            dialog_border: rgb(97, 97, 97),
            diff_insert: rgb(41, 68, 54),
            diff_delete: rgb(92, 61, 61),
            exec_line: rgb(45, 96, 153),
            accent: rgb(74, 136, 199),
            vcs_added: rgb(98, 151, 85),
            vcs_modified: rgb(104, 151, 187),
            vcs_deleted: rgb(128, 128, 128),
            vcs_untracked: rgb(209, 103, 90),
            vcs_conflict: rgb(255, 107, 104),
            field: rgb(152, 118, 170),
            type_name: rgb(181, 182, 227),
            macro_name: rgb(144, 139, 37),
        }
    }

    /// The color called `name` in `[theme]` (see [`FIELDS`]).
    pub fn color_mut(&mut self, name: &str) -> Option<&mut Color> {
        Some(match name {
            "bg" => &mut self.bg,
            "fg" => &mut self.fg,
            "gutter_fg" => &mut self.gutter_fg,
            "gutter_bg" => &mut self.gutter_bg,
            "current_line" => &mut self.current_line,
            "selection" => &mut self.selection,
            "secondary_caret" => &mut self.secondary_caret,
            "search_match" => &mut self.search_match,
            "usage_read" => &mut self.usage_read,
            "usage_write" => &mut self.usage_write,
            "search_current" => &mut self.search_current,
            "brace" => &mut self.brace,
            "keyword" => &mut self.keyword,
            "function" => &mut self.function,
            "number" => &mut self.number,
            "string" => &mut self.string,
            "comment" => &mut self.comment,
            "todo" => &mut self.todo,
            "preproc" => &mut self.preproc,
            "tab_bg" => &mut self.tab_bg,
            "tab_active_bg" => &mut self.tab_active_bg,
            "tab_fg" => &mut self.tab_fg,
            "status_bg" => &mut self.status_bg,
            "status_fg" => &mut self.status_fg,
            "error" => &mut self.error,
            "warning" => &mut self.warning,
            "dialog_bg" => &mut self.dialog_bg,
            "dialog_border" => &mut self.dialog_border,
            "diff_insert" => &mut self.diff_insert,
            "diff_delete" => &mut self.diff_delete,
            "exec_line" => &mut self.exec_line,
            "accent" => &mut self.accent,
            "vcs_added" => &mut self.vcs_added,
            "vcs_modified" => &mut self.vcs_modified,
            "vcs_deleted" => &mut self.vcs_deleted,
            "vcs_untracked" => &mut self.vcs_untracked,
            "vcs_conflict" => &mut self.vcs_conflict,
            "field" => &mut self.field,
            "type_name" => &mut self.type_name,
            "macro_name" => &mut self.macro_name,
            _ => return None,
        })
    }

    /// The theme with the `[theme]` colors of config.toml over it, and why an entry changed
    /// nothing (that entry keeps the built-in color).
    pub fn with_overrides<'a>(
        mut self,
        colors: impl IntoIterator<Item = (&'a String, &'a String)>,
    ) -> (Theme, Vec<String>) {
        let mut problems = Vec::new();
        for (name, text) in colors {
            match (self.color_mut(name), parse_color(text)) {
                (Some(slot), Some(c)) => *slot = c,
                (None, _) => problems.push(format!("[theme] {name}: keine Farbe dieses Namens")),
                (Some(_), None) => problems.push(format!("[theme] {name} „{text}“ ist keine Farbe (#rrggbb)")),
            }
        }
        (self, problems)
    }

    pub fn kind(&self, k: char) -> Color {
        match k {
            'f' => self.function,
            'm' | 'c' | 'e' => self.field,
            's' | 'k' => self.keyword,
            '#' => self.preproc,
            _ => self.fg,
        }
    }

    /// Color and italic flag of a semantic token category (CLion Darcula).
    pub fn sem(&self, s: Sem) -> (Color, bool) {
        match s {
            Sem::Function => (self.function, false),
            Sem::Macro => (self.macro_name, false),
            Sem::Type => (self.type_name, false),
            Sem::Field => (self.field, false),
            Sem::EnumMember | Sem::GlobalVar => (self.field, true),
            Sem::Inactive => (self.comment, false),
        }
    }

    pub fn tok(&self, t: Tok) -> Color {
        match t {
            Tok::Keyword | Tok::Type => self.keyword,
            Tok::Function => self.function,
            Tok::Number => self.number,
            Tok::String => self.string,
            Tok::Comment => self.comment,
            Tok::Preproc => self.preproc,
            Tok::Ident | Tok::Punct | Tok::Text => self.fg,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(field, value)` as `Debug` prints them: every field of the struct, whatever FIELDS says.
    fn debug_fields(t: &Theme) -> Vec<(String, String)> {
        let d = format!("{t:?}");
        let inner = d.trim_start_matches("Theme { ").trim_end_matches(") }");
        inner.split("), ").filter_map(|p| p.split_once(": ")).map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn fields_name_every_color_once() {
        let t = Theme::darcula();
        let names: Vec<String> = debug_fields(&t).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, FIELDS, "FIELDS lists every field of Theme in order");
        for name in FIELDS {
            let mut changed = Theme::darcula();
            *changed.color_mut(name).unwrap_or_else(|| panic!("color_mut({name})")) = rgb(7, 7, 7);
            let diff: Vec<_> = debug_fields(&changed)
                .into_iter()
                .zip(debug_fields(&t))
                .filter(|(a, b)| a != b)
                .map(|(a, _)| a)
                .collect();
            assert_eq!(diff, [(name.to_string(), "Rgb(7, 7, 7".to_string())], "{name} changes exactly its field");
        }
        assert!(t.clone().color_mut("nope").is_none());
    }

    #[test]
    fn colors_as_written_in_config() {
        assert_eq!(parse_color("#CC7832"), Some(rgb(204, 120, 50)));
        assert_eq!(parse_color("#cc7832"), Some(rgb(204, 120, 50)));
        assert_eq!(parse_color(" #fA0 "), Some(rgb(255, 170, 0)));
        assert_eq!(parse_color("DarkGray"), Some(Color::DarkGray));
        assert_eq!(parse_color("red"), Some(Color::Red));
        assert_eq!(parse_color("default"), Some(Color::Reset));
        assert_eq!(parse_color("Reset"), Some(Color::Reset));
        for bad in
            ["", "#", "#12", "#1234", "#12345g", "cc7832", "#ccc7832", "rot", "#\u{e9}\u{e9}\u{e9}", "#+12345", "#ü1"]
        {
            assert_eq!(parse_color(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn overrides_apply_and_bad_ones_are_named() {
        let colors: std::collections::BTreeMap<String, String> =
            [("keyword", "#123456"), ("bg", "#000"), ("keywrod", "#123456"), ("fg", "pink"), ("field", "white")]
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
        let (t, problems) = Theme::darcula().with_overrides(&colors);
        assert_eq!(t.keyword, rgb(0x12, 0x34, 0x56));
        assert_eq!(t.tok(Tok::Keyword), rgb(0x12, 0x34, 0x56));
        assert_eq!(t.bg, rgb(0, 0, 0));
        assert_eq!(t.fg, Theme::darcula().fg, "an invalid color keeps the built-in one");
        assert_eq!(t.sem(Sem::Field), (Color::White, false));
        assert_eq!(t.kind('m'), Color::White);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("keywrod")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("„pink“")), "{problems:?}");
        let (same, none) = Theme::darcula().with_overrides(&std::collections::BTreeMap::new());
        assert_eq!(format!("{same:?}"), format!("{:?}", Theme::darcula()));
        assert!(none.is_empty());
    }
}
