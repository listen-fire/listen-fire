---
"@listen-fire/movement-lang": patch
---
A record type can be written by the walk that reaches it, `<pipeline-[b:Bases WHERE b.Name == "Ops"]->-[:Deals]->>`, wherever a type is written. The checker types it with the same walk a function's body takes, so the type and the body's walk land on one type, and where the walk lands nowhere both are refused with the same words. A type reads no records, so a walk through a collection the module only writes to is a type. A type's WHERE that reads more than its hops and literals is refused with the new diagnostic `MOV_TYPE_WHERE_NOT_LITERAL`. The refusal of a type of more than one hop, and its offer of the one hop type, are gone.
