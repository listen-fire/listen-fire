---
"@listen-fire/engine": minor
"@listen-fire/engine-contracts": minor
"@listen-fire/module-kit": minor
---

A run's limit counts requests to outside systems: `maxRunRequests` in `lf.yaml`, 10,000 by default, kept across the run's waits. A run that passes it fails with `RunRequestLimitExceeded` (the host's answer kind is `request_limit`). A request is counted where it is made: the requests a Node served module states in its answer's `requests`, or 1 when it states none; each web request of a WebAssembly module, whether or not it declares `hostLimits`; the host's read of a file link; a token refresh the host sends; a `fire`'s file fetches. Calls to a model, the judge and text from scans are priced by the run's cost limit and are not counted. The embed host and the fragment API have no request limit. A value in `lf.yaml` that cannot be read stops `listen-fire` when it starts, naming the setting.

The module kit states `requests` on every answer: the web requests the call sent through `ctx.fetch`, retries included, and not the requests to the host's own address. `PROTOCOL_MINOR` is 12 (adapter protocol 2.12, a host behaviour: a module states no minor for it); an older host ignores `requests`, and a host refusing a newer module says it speaks 2.0–2.12.

### Breaking

- From 0.18.0 a run's limit counts requests to outside systems, not calls to modules. Why: the limit of 2,000 calls to modules stood in for three different costs and stopped an ordinary program, one that read three fields of each deal failed at 334 deals. What to change: nothing, for a program that stopped at 2,000 calls; set `maxRunRequests` in `lf.yaml` to use another number.
- `REMOTE_ADAPTER_MAX_CALLS_PER_RUN` is retired. A host that sets it refuses every run, naming it. Unset the variable, and write `maxRunRequests` in `lf.yaml` if you need another number.
- The failure `AdapterCallCeilingExceeded` is now `RunRequestLimitExceeded`: it is another limit, not a new text for the old one. Change anything that looks for the old name. The Rust host answers the kind `request_limit` where it answered `call_ceiling`; only the TypeScript host still answers `call_ceiling`.
- A run's count is kept in the store, so a store module must answer `runs.requests` and `runs.addRequests` (a separate entry below).
