//! The HTTP and WebSocket surface, and the protocol driver behind it.
//!
//! Two rules shape this crate. A slow client is *reset*, never buffered: the per-connection queue
//! is bounded and overflow drops that pane's patches in favour of one `grid.reset`, because a
//! phone on a bad link must not be able to grow the node's memory. And the style table is per
//! connection, because the protocol only promises id stability for the life of a socket.

mod absent;
pub mod adopt;
mod answer_api;
pub mod approvals;
mod arrange;
pub mod asking;
pub mod assetlinks;
pub mod assets;
pub mod attach;
pub mod away;
pub mod book;
pub mod caps;
pub mod child;
mod claude_mode;
pub mod clipboard;
pub mod config;
pub mod conversations;
pub mod convo;
pub mod copy;
mod created;
pub mod desk;
pub mod device_watch;
pub mod docker;
pub mod find;
pub mod forward;
pub mod forwarded;
pub mod fs;
pub mod git;
mod git_worktrees;
mod grants_api;
pub mod herd;
mod herd_files;
pub mod history;
pub mod holds;
pub mod hooks;
pub mod http;
pub mod installer;
pub mod listening;
pub mod lost;
pub mod manage;
pub mod mcp_install;
pub mod mesh;
pub mod muffit;
pub mod names;
pub mod order;
mod original;
pub mod outbox;
pub mod paste;
pub mod pasted;
pub mod pending;
pub mod push;
pub mod reads;
pub mod relay;
mod relay_transfer;
pub mod restore;
mod search;
pub mod served;
pub mod serving;
pub mod session;
pub mod sessions;
pub mod ssh;
pub mod state;
pub mod stream_tickets;
pub mod structure;
pub mod submit;
pub mod tags;
pub mod toast;
pub mod update;
pub mod upload;
pub mod upload_peer;
pub mod upload_route;
pub mod visits;
pub mod wake;
pub mod warm;
pub mod wire;
mod worktrees;
pub mod zipped;

pub use config::{Config, ConfigError};
pub use state::{BUILD, Node};
