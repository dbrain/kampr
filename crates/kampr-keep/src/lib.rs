#[doc(hidden)]
pub mod boot;
mod ctl;
mod dir;
mod keeper;
mod launch;
mod log;
mod notify;
mod pipe;
mod procs;
mod sizes;
mod sys;
mod upgrade;

pub use ctl::{borrow, claim_size, close, state, write};
pub use dir::{
    CTL, EXIT, Ending, Exit, HOSTS, Host, HostGuard, How, Image, KEEPER, KeeperInfo, Mode, SessionDir, Size,
    Spec, attach_holder, list, list_tree, make_private_dir, new_id, orphans, register_host, root, runtime,
    view_holder,
};
pub use keeper::{HANDOVER, UNWATCHED, serve};
pub use launch::{Launch, UNIT_PREFIX, spawn, spawn_after, unit_name};
pub use log::{DEFAULT_CAP, SEGMENT, segment_name, segments};
pub use pipe::{PipeDir, PipeEntry, PipeLog, PipeRead, SeqReader};
pub use procs::{Proc, ProcState};
pub use sizes::{Replay, Resize, SIZES, SizedReader, size_at, sizes};
pub use upgrade::{stale, upgrade_stale, upgrade_while};

pub fn own_exe() -> std::io::Result<std::path::PathBuf> {
    sys::own_exe()
}
