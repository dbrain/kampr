# Mounting a node's files (ideas, not a plan)

**Status: notes.** Parked behind the MCP server (docs/28). Nothing here is decided.

The goal: Claude runs on one machine and the code lives on another. Builds and tests run on the
remote machine through `kampr_run`. Claude's own Read, Edit and Grep work on a local folder that is
the remote tree. No file ops on the wire for agents: the terminal already covers what a file tool
would, and a mount is what makes the local editing tools work.

## Mounting with what the OS already has

A local `kampr` process serves a remote tree to the OS through a protocol the OS mounts with no
kernel extension:

- **NFSv3 on loopback** (the route rclone's `nfsmount` and fuse-t take). Linux and macOS both mount
  it out of the box, so there is no macFUSE and no FSKit. A Rust server crate (`nfsserve`, say)
  would need checking for upkeep before anything leans on it.
- **FUSE** where it is already installed, later.
- **Windows:** WinFsp, or a WebDAV mount, if it is ever wanted.

Behind the loopback server, reads and writes travel the mesh to the node that owns the files. That
needs a file channel on the wire: whole-file and ranged reads, writes, stat, list, rename and remove,
plus a change feed. It would be internal to the mount, not a tool an agent calls.

## Dynamic, and per connection

- **The MCP sets mounts up and tears them down**: `kampr_mount(node, path)` returns a local
  directory, `kampr_unmount` ends it. The mount lives as long as the grant that asked for it, or
  the MCP session, whichever ends first, so nothing lingers.
- **Authed per connection:** the loopback server answers only the local user, and its channel to
  the hub uses the agent's grant. Revoking the grant kills its mounts within the 2 s a revoke
  already takes.
- **Where it appears:** one root, `~/kampr/<node>/<path>`, like autofs. A mount nobody has touched
  for a while is dropped and comes back on the next access, so the folder costs nothing when idle.

## Not holding everything forever

- **Lazy:** list a directory when it is opened and read a file when it is read. Nothing is
  prefetched beyond what the OS asks for.
- **A small cache** keyed by path, size and mtime, revalidated against the change feed. Bounded and
  evicted, never a mirror.
- **Big trees stay remote:** `target/`, `node_modules` and `.git/objects` are read when needed and
  never warmed. Git runs on the node through the terminal, not over the mount.

## What a mount will not do well

- Latency on every miss, and no inotify across it. A watcher on the laptop sees nothing.
- Git, builds and anything that walks the whole tree belong on the node.
- Locks and mmap are best effort.
- Two writers, the agent on the mount and a person in a terminal on the node, race exactly as they
  would on NFS.
