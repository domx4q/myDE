//! Minimal LSP client: JSON-RPC framing, the server process and the few protocol types myDE uses.

pub mod protocol;
pub mod rpc;

pub use serde_json;
pub mod client;
pub mod dap;
pub use client::{LspClient, LspEvent};
