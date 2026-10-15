//! Without the `terminal` feature (Spec 11.1): the window never opens.

use crate::app::App;

#[derive(Default)]
pub struct TermState {
    pub open: bool,
    pub focused: bool,
}

impl App {
    pub fn terminal_focused(&self) -> bool {
        false
    }
}
