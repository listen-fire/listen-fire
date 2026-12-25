---
"@listen-fire/movement-lang": patch
---
Narrow break: a parameter's type, a return type and a closure's parameter are checked by one sequence, so each is refused for what the others are. A return type or a closure's parameter naming the adapter where the connection's name belongs is refused with `MOV_ADAPTER_NOT_CONSTRUCTED`, and a closure's parameter naming nothing in scope with `MOV_NAME_UNRESOLVED`; 0.18.1 checked both clean. A return type of two hops whose WHERE no walk in a body repeats is refused until a later step of this release files the base the WHERE selects.
