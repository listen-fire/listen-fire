-- @lf/postgres-store, migration 20: the keys and JSON values a module keeps
-- (module state), named by a credential's state id and the module's package,
-- with one usage row per state holding its key count, its bytes (keys plus
-- values) and the place the next new key takes. The limits are read from the
-- usage rows (src/module_state.rs).
CREATE TABLE lf.module_state (
  team_id uuid NOT NULL,
  state_id text NOT NULL,
  module text NOT NULL,
  key text NOT NULL,
  value text NOT NULL,
  place bigint NOT NULL,
  PRIMARY KEY (team_id, state_id, module, key)
);
CREATE INDEX module_state_place_idx ON lf.module_state (team_id, state_id, module, place);
CREATE TABLE lf.module_state_usage (
  team_id uuid NOT NULL,
  state_id text NOT NULL,
  module text NOT NULL,
  keys bigint NOT NULL,
  bytes bigint NOT NULL,
  next_place bigint NOT NULL,
  PRIMARY KEY (team_id, state_id, module)
);
