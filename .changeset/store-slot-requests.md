---
"@listen-fire/engine": minor
---

The store slot keeps a run's request count across its waits, as it keeps its spend: `runs.requests` answers it and `runs.addRequests` adds to it ([the store slot](../docs/contracts/store-slot.md)). listen-fire's sqlite store gains a column `requests_made` on its runs, added to an older state file as the spend column was, and the Postgres store's migration 23 adds `lf.trigger_run.requests_made`.

### Breaking

- From 0.18.0 a store module must answer `runs.requests` and `runs.addRequests`. Why: a run's request limit is kept across a wait, and the count lives with the run. What to change: a store module built outside this repository adds the two methods (the Rust kit's `Store` trait gains `requests` and `add_requests`, both required). A run fails by name when the store does not, with `the store module … does not answer runs.addRequests, which listen-fire 0.18 needs`.
