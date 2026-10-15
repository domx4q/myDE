//! Without the `notes` feature (Spec 11.1): no reading view. A value of this type cannot exist,
//! so every `Some(reading)` branch is dead code the compiler removes.

use crate::app::App;
use myde_core::Rope;

pub enum Reading {}

impl Reading {
    pub fn search_text(&self) -> Rope {
        match *self {}
    }

    pub fn hits(&self, _matches: &[(usize, usize)]) -> Vec<(usize, usize, usize)> {
        match *self {}
    }

    pub fn move_to(&mut self, _line: usize, _extend: bool) {
        match *self {}
    }

    pub fn scroll(&mut self, _delta: isize) {
        match *self {}
    }

    pub fn width(&self) -> usize {
        match *self {}
    }

    pub fn set_goto_text(&mut self, _text: String, _nth: usize) {
        match *self {}
    }

    pub fn jump_to_match(&mut self, _matches: &[(usize, usize)]) -> Option<usize> {
        match *self {}
    }
}

impl App {
    pub(crate) fn reading_active(&self) -> bool {
        false
    }

    pub(crate) fn reading_dispatch(&mut self, _id: &str) -> Option<bool> {
        None
    }

    pub(crate) fn reading_find_step(&mut self, _matches: &[(usize, usize)], _forward: bool) {}

    pub(crate) fn reading_press(&mut self, _row: usize) {}

    pub(crate) fn reading_drag(&mut self, _row: usize) {}

    pub(crate) fn reading_release(&mut self) {}
}
