---
"@listen-fire/movement-lang": patch
---
Narrow break: a return type is checked as a parameter's type is. A return type of more than one hop, which 0.18.1 left untyped, is now the record its walk lands on, so a `return` that hands back another record is refused with `MOV_RETURN_TYPE`, and a read off the call's result is checked against the landing. A return type's walk that lands nowhere, its WHERE that reads more than its hops and literals, a one hop type the connection does not have and a name in a record of values that is no type are refused where the type is written, as a parameter's are. The same holds for a closure's return type and for the parameters and return of a closure type.
