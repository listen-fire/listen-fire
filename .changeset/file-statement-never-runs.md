---
"@listen-fire/movement-lang": patch
---
A statement written at the top of a file that is neither a declaration nor a binding is refused with the new code `MOV_FILE_STATEMENT_NEVER_RUNS`: `function h() { … }` then `h()` checked clean, and the call never ran, since code runs only when an export is run, when a `fire` in another function starts it, or when a listen receives an event. The same holds for a write, an `if`, a walk's block, a `match`, a `link`, an `unlink`, a `delete`, a `refresh`, a wait, a `fail`, a collection operation and a combinator there. The message says to put the statement inside a function and run that function's export, fire that function from another function, or put it in a listen. A `fire` and a `return` there keep their own refusals.
