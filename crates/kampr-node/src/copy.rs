//! Files and directories copied between machines for an agent (docs/28 §"Copying files"). The hub
//! judges a copy, hands its asker a ticket, and carries the bytes; each node it touches resolves
//! and reads or writes its own paths.
//!
//! The bytes cross the mesh on the lanes an attachment and an upload already have, so a copy is
//! held to the same window and overtaken by the same frames.

mod ask;
mod ends;
mod look;
mod peer;
mod record;
mod route;
mod tickets;

pub(crate) use ask::ask;
pub(crate) use look::served as looked;
pub(crate) use peer::{Receiving, fault_in, receive, served as packed, stopped};
pub(crate) use route::{give, take};
pub(crate) use tickets::Copies;

/// The op an agent asks for a copy with, and what a node offers when it can be either end of one.
pub const OP: &str = "file.copy";
/// What a hub asks a node about its end of a copy.
pub const LOOK: &str = "file.stat";
