---
"@listen-fire/movement-lang": patch
---

A listen can declare the function it fires as a block (`listen to events-[s:Scrolls]-> fire Name { … }`): the parser lowers it to a function `Name` of one parameter, the last hop's binder, typed by what lands (or by the landing type `<T>` the listen states). A block with no `fire Name` is a parse error that shows the form. The AST marks the listen `inline` and the function `listenHandler`. `a ?? b` is `coalesce(a, b)`: the expression tree keeps it as the binary operator `??`, and mixing it with `||` or `&&` unparenthesised is a parse error. One checker code is new: `MOV_LISTEN_HANDLER_CALLED`. The committed wasm artifact carries the change.
