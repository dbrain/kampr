-- docs/30 §4: tags this hub's operator put on a machine, space-separated as the grammar allows.
CREATE TABLE machine_tags (
    node_id TEXT PRIMARY KEY NOT NULL,
    tags TEXT NOT NULL
);
