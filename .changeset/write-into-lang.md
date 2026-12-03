---
"@listen-fire/movement-lang": patch
---

A recorded write into a graph the run built names it (`into: { name, path }`, from `places` on), and at `values` a collection function's parameters (`e` in `map(xs, (e) => { … })`) are recorded at each member, as a walk's names are. From `places` on, a collection built-in (`map`, `filter`, `reduce`, `List.groupBy`, `List.keyBy`, `sort`) counts its members as a walk counts its landings: a `block` with its name as `root`, `positions` and `recorded`, so a reader knows how many members ran past the 20 the trace follows. The trace stays version 1. The committed wasm artifact carries the engine change.
