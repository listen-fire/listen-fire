---
"@listen-fire/movement-lang": patch
---
The check's answer carries one more stamp, `resolvedType`, on each node's field and each type argument (`members(<T>)`): the type the written type resolved to, or null where the check typed it as nothing. The engine types an extraction's fields and lists `members` by it, and no longer resolves a written type itself. Narrow break: a node's field typed by a `type` alias of a borrowed field (`type S = <pipeline-[:Deals]->.Stage>`, then `Stage: <S>`) was extracted untyped by 0.18.1, taking any reply; it now offers the choices the check typed it with, and takes a reply outside them as no value. `stampOf` reads the new stamp.
