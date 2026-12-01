-- Where the operator put each machine, for every client of this hub.
CREATE TABLE herd_order (
    node_id  TEXT PRIMARY KEY,
    position INTEGER NOT NULL
) STRICT;
