-- How a hub is dialled, kept on its row: the secret a gating proxy in front of it asks for, and
-- whether the operator chose cleartext to an address that is not private.
ALTER TABLE mesh_nodes ADD COLUMN gate TEXT;
ALTER TABLE mesh_nodes ADD COLUMN insecure INTEGER NOT NULL DEFAULT 0;

-- A node id is what a hub routes on, so one active key holds it. Nothing enforced that before, and
-- an id a hosted enrolment wrote twice stays with the newest key: it is the one a machine that
-- was reinstalled or added again now dials with.
UPDATE mesh_nodes SET revoked_at = CAST(strftime('%s', 'now') AS INTEGER)
WHERE revoked_at IS NULL
  AND EXISTS (
    SELECT 1 FROM mesh_nodes AS newer
    WHERE newer.node_id = mesh_nodes.node_id
      AND newer.revoked_at IS NULL
      AND (newer.created_at > mesh_nodes.created_at
           OR (newer.created_at = mesh_nodes.created_at AND newer.pubkey > mesh_nodes.pubkey))
  );

CREATE UNIQUE INDEX mesh_nodes_active_node_id ON mesh_nodes(node_id) WHERE revoked_at IS NULL;
