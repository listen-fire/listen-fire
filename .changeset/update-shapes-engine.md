---
"@listen-fire/engine": patch
---

The schema projection files the write shape of a type nothing may create under `updateShapes` when its adapter updates in place (`supportsInPlaceUpdate`), so the checker can hold `write t { … }` to the type's fields. Such a type is in neither `writableRoots` nor `createShapes`, which still say what may be created.
