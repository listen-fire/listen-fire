---
"@listen-fire/movement-lang": patch
---
Narrow break: a written type's one hop is typed as a walk's hop is, wherever the type is written. `function take(d: <pipeline-[b:Bases WHERE b.Nope == "x"]->>)` checked clean in 0.18.1 and is now refused with `MOV_UNKNOWN_PROPERTY`; a one hop WHERE that reads a top level name is refused with `MOV_TYPE_WHERE_NOT_LITERAL`, a type test's too (`if (d is <pipeline-[x:Deals WHERE x.Owner == owner]->>)` was accepted and held of no record at run; write `if (d is <pipeline-[:Deals]->> && d.Owner == owner)`); a type written off a record (`<bases-[:Nope]->>`) is refused with `MOV_TRAVERSE_UNKNOWN_EDGE`. A type test's `#` hop is refused with `MOV_META_HOP_RETIRED`, and a type test through an alias of the adapter is refused once, at the alias.
