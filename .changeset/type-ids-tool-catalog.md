---
"@listen-fire/movement-lang": patch
---
`listen-fire` keys every type in a connection's catalog by its module's own id, with the name it shows beside it: two types of one name in one connection are two types, a program that names one by that name alone is refused with `MOV_TYPE_NAME_AMBIGUOUS`, and a module whose type ids differ from its names is matched by its listens. A module that lists two different types under one id is refused where it is described.
