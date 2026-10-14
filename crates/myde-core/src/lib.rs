//! myDE core: editor logic without UI.
pub mod fileio;
pub mod selection;
pub mod testutil;
pub mod text;

pub use ropey::Rope;
pub use selection::{Selection, Selections};
pub mod transaction;
pub use transaction::{Assoc, Change, Transaction};
