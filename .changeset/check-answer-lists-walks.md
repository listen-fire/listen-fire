---
"@listen-fire/movement-lang": patch
"@listen-fire/engine-contracts": patch
"@listen-fire/engine": patch
---

The check answer lists each walk a function makes from a connection (`walks`): the function, the connection and its module, where it is written, whether it is a wait, and each hop as a listen plan's (its edge, the record types it leaves and lands on, its alias and its WHERE whole). A walk inside `exists(…)`, a call's argument, a hop's WHERE or a closure is listed; text in a string never is. `functionWalksOf(answer)` (`@listen-fire/engine`) reads them, typed by `FunctionWalk` and `WalkHop` (`@listen-fire/engine-contracts`); with `isPurePredicate` a host tells whether the engine hands a hop's WHERE to the module.
