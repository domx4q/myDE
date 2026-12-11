//! Without the `vim` feature (Spec 11.1): the editor works the JetBrains way only.

use crate::app::App;
use myde_core::Change;
use ratatui::crossterm::event::KeyEvent;
use std::path::Path;

#[derive(Default)]
pub struct VimState;

impl VimState {
    pub(crate) fn map_marks(&mut self, _path: &Path, _log: &[Vec<Change>]) {}
}

impl App {
    pub(crate) fn vim_start(&mut self) {}

    pub(crate) fn vim_toggle(&mut self) -> bool {
        false
    }

    pub(crate) fn vim_key(&mut self, _k: &KeyEvent) -> bool {
        false
    }

    pub(crate) fn vim_sync(&mut self) {}

    pub(crate) fn vim_click(&mut self) {}

    pub(crate) fn vim_record_paste(&mut self, _text: &str) {}

    pub(crate) fn vim_paste(&mut self, _text: &str) -> bool {
        false
    }

    pub fn vim_status(&self) -> Option<String> {
        None
    }

    pub(crate) fn vim_opens_ex(&self, _k: &KeyEvent) -> bool {
        false
    }

    pub(crate) fn vim_cmdline(&self) -> Option<(String, usize)> {
        None
    }

    pub(crate) fn vim_block(&self, _i: usize) -> Option<usize> {
        None
    }

    pub(crate) fn vim_highlights(&mut self, _i: usize) -> std::rc::Rc<Vec<(usize, usize)>> {
        std::rc::Rc::default()
    }
}
