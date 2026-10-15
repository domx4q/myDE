//! myDE terminal UI building blocks (rendering functions, input normalization).

pub mod chrome;
pub mod console;
pub mod debugwin;
pub mod editor;
pub mod field;
pub mod findpath;
pub mod goto;
pub mod graphics;
pub mod input;
pub mod overlays;
pub mod popups;
pub mod reading;
pub mod shapes;
pub mod termkeys;
pub mod theme;
pub mod toolwin;
pub mod tree;
pub mod vcs;
pub mod view;

use ratatui::buffer::Buffer;

/// Buffer content as one string per row (symbols only).
pub fn buffer_lines(buf: &Buffer) -> Vec<String> {
    let a = buf.area;
    (a.y..a.bottom()).map(|y| (a.x..a.right()).map(|x| buf[(x, y)].symbol()).collect()).collect()
}
