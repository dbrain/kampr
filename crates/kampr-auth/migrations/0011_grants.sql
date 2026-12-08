-- docs/28: what an agent device may do without asking. A device with no row is `yolo`, which is
-- what every phase 1 grant was.
CREATE TABLE grant_policies (
    device_id  TEXT PRIMARY KEY REFERENCES devices(id) ON DELETE CASCADE,
    mode       TEXT NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE grant_rules (
    id         TEXT PRIMARY KEY,
    device_id  TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    action     TEXT NOT NULL,
    node       TEXT,
    cwd        TEXT,
    expires_at INTEGER,
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX grant_rules_by_device ON grant_rules(device_id);
