---
"@listen-fire/movement-lang": minor
"@listen-fire/engine": minor
"@listen-fire/engine-contracts": minor
---

The `fire` statement, and `fire` as a reserved word (a binding, parameter, alias, import or function called `fire` is refused, which a 0.16 program may have): `fire Name(arguments)` starts a new run of a top level function on the text the project holds now, and the firing run carries on. Four checker codes (`MOV_FIRE_NOT_FUNCTION`, `MOV_FIRE_NOT_TOP_LEVEL`, `MOV_FIRE_CLOSURE_ARG`, `MOV_FIRE_OUTSIDE_FUNCTION`) and four engine failure codes (`MOVENG_FIRE_CAP`, `MOVENG_FIRE_MISSING`, `MOVENG_FIRE_MISFIT`, `MOVENG_FIRE_UNSERVED`). The host families gain the optional `runs` family with the method `fire`, a run's input gains `args`, and the run trace gains the kind `fired` and moves to version 2. The committed wasm artifact carries the change.
