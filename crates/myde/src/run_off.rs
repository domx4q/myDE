//! Without the `run` feature (Spec 11.1): the Run window never opens.

use crate::app::App;

#[derive(Default)]
pub struct RunState {
    pub open: bool,
    pub focused: bool,
}

impl App {
    pub fn run_focused(&self) -> bool {
        false
    }
}
