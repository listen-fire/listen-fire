---
"@listen-fire/movement-lang": patch
---

A host can ask a run's trace to record each step (`recording` on the run's input). Absent, the trace is exactly today's. `none` keeps today's kinds without their data members; `places` adds each step's file, line and address and the new kinds (`recording`, `statement`, `assign`, `call`, `return`, `write`, `failure`, `parked`, `values_left_out`); `values` adds what each step set or saw, capped. The committed wasm artifacts carry the engine and parser changes behind it. `listen-fire run --record <none|places|values>` records a run, and `listen-fire runs show` prints each recorded step at its file and line.
