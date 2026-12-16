-- @lf/postgres-store, migration 21: a row for each file this installation
-- stored, named by its tenant and file id, with its run, its size in bytes,
-- when it was stored (milliseconds since the Unix epoch) and, when it came
-- from a vendor, the owner, credential and handle it came by. A copy made for
-- a vendor to fetch is kind vendor_copy. Every query filters by team_id
-- (src/stored_files.rs).
CREATE TABLE lf.stored_file (
  team_id uuid NOT NULL,
  file_id text NOT NULL,
  stored_at bigint NOT NULL,
  run text,
  size bigint NOT NULL CHECK (size >= 0),
  from_owner text,
  from_handle text,
  from_credential text,
  kind text NOT NULL CHECK (kind IN ('stored', 'vendor_copy')),
  CHECK ((from_owner IS NULL) = (from_handle IS NULL)),
  PRIMARY KEY (team_id, file_id)
);
CREATE INDEX stored_file_from_idx ON lf.stored_file (team_id, run, from_owner, from_handle);
CREATE INDEX stored_file_at_idx ON lf.stored_file (team_id, stored_at);
