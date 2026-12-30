//! The client half of the wire protocol, with no terminal attached.
//!
//! It dials a node, holds the greeting, the herd and one decoded grid per pane, and keeps the
//! socket up across an outage. Everything a Kampr client has to get right that is not *drawing* —
//! the reset/patch link rule, the open error vocabulary, the unasked third greeting frame, the
//! mid-connection role change — lives here so the TUI is not the only thing that can ever use it.
//!
//! **The decoding is [`kampr_mesh::shadow`]'s.** A hub already decodes exactly these frames into
//! exactly these cells, and a second implementation of `decode_row` is a second set of Unicode
//! width bugs.
//!
//! Two rules shape the state it keeps. Grids **survive a reconnect**, marked stale and swapped on
//! the `grid.reset` that follows — a full grid is about 3 KB and herdr coalesces bursts to end
//! state, so there is never a backlog to drain and never a spinner. And nothing is ever
//! optimistically mutated: a `manage` op waits for the `herd.patch`, because the node is
//! authoritative.

pub mod admin;
pub mod argv;
pub mod autos;
pub mod away;
pub mod branch_pull;
pub mod client;
pub mod convo;
pub mod copy;
pub mod dial;
pub mod fleet;
pub mod forward;
pub mod frames;
pub mod git;
pub mod herd;
pub mod history;
pub mod hooks;
pub mod http;
pub mod notices;
pub mod pair;
pub mod pane;
mod pastes;
pub mod profile;
pub mod pulls;
pub mod resolve;

pub use autos::{
    AutoAbout, AutoAct, AutoDone, AutoField, AutoKind, AutoList, AutoQueued, AutoRule, AutoStarter,
    AutoTrigger, AutoWaiting, AutoWhen, AutoWould,
};
pub use away::{AwayAgent, AwaySummary};
pub use branch_pull::BranchPull;
pub use client::{Client, ManageError, Policy, State};
pub use convo::ConvoUpdate;
pub use dial::{DialError, ws_url};
pub use frames::{
    BookEntry, Caps, ClaudeHooks, Clipboard, ConvoPage, Event, Failure, FleetBook, Hello, Managed, NodeCaps,
    Pasted, Pending, PendingField, PendingOption, Role, Security, SessionCaps,
};
pub use herd::{Gone, Herd, NodeGroup};
pub use history::{HistoryEntry, SearchHit};
pub use http::{Address, Api};
pub use notices::{Notice, NoticeAct, NoticePane};
pub use pair::{Minted, PairError, Paired, Redeemed, mint, pair, redeem, set_grant_mode};
pub use pane::PaneState;
pub use profile::{AgentGrant, ClientConfig, Profile};
pub use pulls::{Pull, PullAccount, PullBot, PullList};
pub use resolve::{HubOffer, ResolveError, Resolved, Session, Via, hostname, resolve};
