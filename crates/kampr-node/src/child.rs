//! A node hosting another node over a command's stdin and stdout (docs/15 "A child node over a
//! command's stdio"): the host spawns the command and is the hub of the link, the command is its
//! peer. Nothing here knows what the command is.

mod env;
mod guest;
mod host;
pub mod hosted;
mod reach;

pub use env::PeerStdio;
pub use guest::{prepare, serve_parent, settle};
pub use host::{Child, ChildSpec, ChildState, child_node_id, spawn, supervise};
pub use reach::{Ended, Explain, Reach, Refusal};
