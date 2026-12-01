---
"@listen-fire/engine-contracts": patch
---

`RunInput` gains `recording` (`{ level: 'none' | 'places' | 'values' }`, with optional caps), and the run's trace becomes a contract of its own: `RUN_TRACE_VERSION` (1) and the `run-trace` entry in `CONTRACTS` (docs/contracts/run-trace.md). A write's field provenance gains `file` on a `literal` origin from `places` on. Nothing changes for a host that sets no recording option.
