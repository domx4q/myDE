//! Without the `debugger` feature (Spec 11.1): no breakpoints, no Debug window.

use crate::app::App;
use crate::docview::DocView;
use std::path::Path;

#[derive(Default)]
pub struct DebugState {
    pub open: bool,
    pub focused: bool,
}

impl App {
    pub fn debug_focused(&self) -> bool {
        false
    }

    pub(crate) fn exec_line_in(&self, _path: &Path) -> Option<usize> {
        None
    }

    pub(crate) fn gutter_click(&mut self, _row: usize) {}

    pub(crate) fn restore_breakpoints(&mut self, _i: usize) {}

    pub(crate) fn remember_breakpoints(&mut self, _dv: &DocView) {}
}
