---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

The check warns on a walk from a system's root whose filter listen-fire runs itself, for every module, including one that declares no abilities. The warning (`MOV_HOP_FILTER_ENGINE`) says how many records the walk reads and the size at which the run's limit on calls to modules stops it. The catalog snapshot gains two optional members that feed it: `runLimits.moduleCalls`, and `expectedRecords` on a collection. The snapshot stays at contract version 3.
