---
"@listen-fire/movement-lang": patch
---

The describing query (`describeCatalog`, `describeAddress`) marks an edge `u` when a record it lands on can be changed in place: its module updates in place (`supportsInPlaceUpdate`) and the type has fields a write gives, in `writableRoots`, `createShapes` or `updateShapes`. A type its module changes but never creates read as read only (`-[:Theme]-> Theme [r fires]`); it is `-[:Theme]-> Theme [r u fires]`. Marks run `r w u fires`. Each edge gains `update` (that flag) and `spelledName` (its name as a program writes it, `` `Seen By` ``); `write` still means a write along it creates. The legend reads `plain edges read; [r w u fires] read, create, change in place, listen; ! required, * identifying, ~ read only`. The committed wasm artifact carries the change.
