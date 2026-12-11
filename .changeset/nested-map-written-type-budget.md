---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

Starting a run of a program that holds a deeply nested map no longer takes twice as long with each level (new in 0.17.0: 0.18 s at 16 levels, never finishing at 30). The type saved beside each variable for a parked run is left unsaved past 10,000 parts, so a resume checks the whole program text where code ahead names that value.
