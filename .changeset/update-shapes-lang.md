---
"@listen-fire/movement-lang": patch
---

An instance schema gains `updateShapes`: the fields an update in place (`write t { … }`) takes on a type its module updates but never creates. The checker held such an update to nothing, so a wrong enum option, an unknown field or a value its field's type refuses checked clean and failed at run time; it now holds it to the type's fields (`MOV_ENUM_UNKNOWN_VALUE`, `MOV_WRITE_UNKNOWN_FIELD`, `MOV_WRITE_FIELD_TYPE`). An update of a type created only along an edge (its shape in `createShapes`) is held to its fields too; it was unchecked the same way. Creating the update-only type is still refused (`MOV_WRITE_READ_ONLY_EDGE`): `writableRoots` and `createShapes` still say what may be created, and the three registries are disjoint. The catalog snapshot stays version 3. The committed wasm artifact carries the checker change at release.
