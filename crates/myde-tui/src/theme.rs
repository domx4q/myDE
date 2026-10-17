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
        }
    }

    pub fn kind(&self, k: char) -> Color {
        match k {
            'f' => self.function,
            'm' | 'c' | 'e' => rgb(152, 118, 170),
            's' | 'k' => self.keyword,
            '#' => self.preproc,
            _ => self.fg,
        }
    }

    /// Color and italic flag of a semantic token category (CLion Darcula).
    pub fn sem(&self, s: Sem) -> (Color, bool) {
        match s {
            Sem::Function => (self.function, false),
            Sem::Macro => (rgb(144, 139, 37), false),
            Sem::Type => (rgb(181, 182, 227), false),
            Sem::Field => (rgb(152, 118, 170), false),
            Sem::EnumMember | Sem::GlobalVar => (rgb(152, 118, 170), true),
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
