---
"@listen-fire/engine": patch
---

The Rust host shim reads a recorded `write` entry's new `into` member (the graph the run built that it went into: `{ name, path }`), and the trace types carry it. A recorded collection function's parameters reach the host as `assign` entries at each member's address, at `values`.
