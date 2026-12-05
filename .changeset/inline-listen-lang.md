---
"@listen-fire/movement-lang": patch
---

A listen's handler can be written as a block on its path (`listen to events-[s:Scrolls]-> { … }`): the parser lowers it to a function of one parameter, the last hop's binder, typed by what lands (or by the landing type `<T>` the listen states). The AST marks the listen `inline` and the function `listenHandler`. `a ?? b` is `coalesce(a, b)`: the expression tree keeps it as the binary operator `??`, and mixing it with `||` or `&&` unparenthesised is a parse error. Two checker codes are new: `MOV_LISTEN_HANDLER_CLASH` and `MOV_LISTEN_HANDLER_CALLED`. The committed wasm artifact carries the change.
