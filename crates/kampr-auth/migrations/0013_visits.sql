-- docs/36 §3: when each session was last looked at from any device of this hub, in unix seconds.
CREATE TABLE visits (
    pane_id TEXT PRIMARY KEY NOT NULL,
    at INTEGER NOT NULL
) STRICT;

-- The newest visit to anything, which outlives the session it was to.
CREATE TABLE visited_last (
    only_row INTEGER PRIMARY KEY CHECK (only_row = 1),
    at INTEGER NOT NULL
) STRICT;

-- Stretches nobody looked at anything for.
CREATE TABLE rests (
    from_at INTEGER PRIMARY KEY,
    to_at INTEGER NOT NULL
) STRICT;
