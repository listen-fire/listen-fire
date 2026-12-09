-- @lf/postgres-store, migration 19: a run records the run that fired it
-- (docs/contracts/store-slot.md, `runs.openFired` and `runs.firedBy`).
-- Null for a run nothing fired, as every run kept before.
ALTER TABLE lf.trigger_run ADD COLUMN fired_by uuid;
CREATE INDEX trigger_run_fired_by_idx ON lf.trigger_run (fired_by) WHERE fired_by IS NOT NULL;
