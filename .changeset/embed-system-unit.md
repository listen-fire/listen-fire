---
'@listen-fire/embed': minor
---

The embedded host has the run host's `system` unit, as `listen-fire` does: a program listens to `system-[e:Events WHERE e.Kind == "Run Failed"]->` with no import and no connect. The host keeps no facts and has no poller, so nothing arrives until the embedder hands it the facts: `systemEvents(records, { cursor, filter })` makes the arrivals and the cursor to keep from a `SystemRecords` the embedder implements, and `dispatch(tenant, { adapterType: 'system', arrivals })` delivers them. A module registered under the adapter type `system` replaces the unit. The unit's description is `crates/lf/data/system_unit.json`, which both versions read.
