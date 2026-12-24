//! Node core: the provider seam, one emulator per pane, and the values that go on the wire.
//!
//! Two probed constraints shape everything here. Nothing in this crate reshapes a pane — rendering
//! is an `observe` stream at the pane's *native* geometry and input goes over the JSON API
//! (probe #17/#18). The one op that does reshape one lives in the node and is asked for by name
//! (ADR 0012); no path through here reaches it. And frames carry end state only, so scrollback comes from `pane.read recent`
//! and never from the stream (probe #25).

pub mod agent_view;
pub mod backoff;
pub mod child_env;
pub mod clipboard;
pub mod conversation;
pub mod deadline;
pub mod desk;
pub mod docker_detail;
pub mod grant;
pub mod herdr_provider;
pub mod keys;
pub mod local_node;
pub mod login;
pub mod modes;
pub mod naming;
pub mod paste;
pub mod placeholder;
pub mod procfs;
pub mod program;
pub mod prompt;
pub mod provider;
pub mod push;
pub mod question;
pub mod registry;
pub mod reporter;
pub mod resume;
pub mod scrollback;
pub mod secretish;
pub mod tile;
pub mod wire;

pub use backoff::Backoff;
pub use herdr_provider::{HerdrConfig, HerdrProvider};
pub use modes::{MouseTracking, PaneModes};
pub use naming::{DEFAULT_TEMPLATE, Fields, Template, TemplateError};
pub use provider::{
    Composite, FleetPane, FleetState, Input, MuffitPane, NativeExit, NativePane, PaneEvent, PaneInfo,
    PaneStream, Provider, RawScrollback, Reflow, split_view, view_key,
};
pub use question::{Question, Shape};
pub use registry::{PaneRegistry, PaneUpdate, Screen, Watcher};
pub use reporter::{Reported, Reporter};
pub use scrollback::ScrollbackDoc;
pub use wire::{ClientMsg, Encoder, ServerMsg};
