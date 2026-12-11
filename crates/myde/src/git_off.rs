//! Without the `git` feature (Spec 11.1): no change signs, no Git colors or dialogs.

use crate::app::App;
use myde_core::diff::Mark;
use ratatui::style::Color;
use std::path::Path;
use std::time::Instant;

#[derive(Default)]
pub struct GitState;

#[derive(Default)]
pub struct DocGit;

impl App {
    pub(crate) fn git_start(&mut self) {}

    pub(crate) fn git_saved(&mut self) {}

    pub(crate) fn git_busy(&self) -> bool {
        false
    }

    pub(crate) fn tick_git(&mut self, _now: Instant) {}

    pub(crate) fn poll_git_task(&mut self) {}

    pub(crate) fn git_color(&self, _path: &Path, _dir: bool) -> Option<Color> {
        None
    }

    pub(crate) fn git_branch(&self) -> Option<&str> {
        None
    }

    pub(crate) fn git_deco(&mut self, _i: usize) -> (Vec<(usize, Mark)>, Vec<String>) {
        Default::default()
    }

    pub(crate) fn annotation_width(&mut self) -> u16 {
        0
    }

    pub(crate) fn annotation_click(&mut self, _line: usize) -> bool {
        false
    }
}
