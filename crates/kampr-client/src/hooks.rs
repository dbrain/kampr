//! The node's hooks socket, as `kampr hook` and `kampr mcp` reach it: one event written, the
//! write half closed, and whatever the node answers read back. The node routes by the caller's
//! pid, so this must run in the process the event is about.

use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;

const MOST: u64 = 4 << 20;

/// An empty answer is the node's "nothing to say", which is also what a request it could not
/// route to a pane gets.
pub fn exchange(socket: &Path, event: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut stream = UnixStream::connect(socket)?;
    stream.write_all(event)?;
    stream.shutdown(Shutdown::Write)?;
    let mut reply = Vec::new();
    stream.take(MOST).read_to_end(&mut reply)?;
    Ok(reply)
}
