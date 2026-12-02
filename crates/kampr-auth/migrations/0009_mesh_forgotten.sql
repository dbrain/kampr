-- Keys the operator forgot. A node this one hosts is enrolled by this one, which would undo it.
CREATE TABLE mesh_forgotten (
    pubkey       TEXT PRIMARY KEY,
    forgotten_at INTEGER NOT NULL
) STRICT;
