//! myDE core: editor logic without UI.
pub mod selection;
pub mod testutil;

pub use ropey::Rope;
pub use selection::{Selection, Selections};
pub mod transaction;
pub use transaction::{Assoc, Change, Transaction};
