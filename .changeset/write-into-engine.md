---
"@listen-fire/engine": patch
---

The Rust host shim reads a recorded `write` entry's new `into` member (the graph the run built that it went into: `{ name, path }`), and the trace types carry it. A recorded collection function's parameters reach the host as `assign` entries at each member's address, at `values`. From `places` on, a collection built-in (`map`, `filter`, `reduce`, `List.groupBy`, `List.keyBy`, `sort`) reaches the host as a `block` entry (`root` its name, `positions` its members, `recorded` how many the trace follows), which the shim reads as a walk's; the trace types say so.
