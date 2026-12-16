-- @lf/postgres-store, migration 22: the time a stored file was first found
-- collectable (a collection deletes a row only when this is an hour old), and the
-- time a collection last started for a tenant (a long running host starts one at
-- most once an hour however many processes there are). See src/collector.rs.
ALTER TABLE lf.stored_file ADD COLUMN condemned_at bigint;
CREATE TABLE lf.stored_file_collection (
  team_id uuid PRIMARY KEY,
  started_at bigint NOT NULL
);
