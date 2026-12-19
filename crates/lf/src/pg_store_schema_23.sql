-- @lf/postgres-store, migration 23: the requests to outside systems a run has made over all its
-- segments, so the run limit continues from its total after a wait.
ALTER TABLE lf.trigger_run ADD COLUMN requests_made bigint NOT NULL DEFAULT 0;
