---
"@listen-fire/movement-lang": patch
---
A function's parameter typed by a type that borrows a connected field (a choice, or a record) takes a value at run, called or fired: the check hands the run the type it resolved each value parameter to, as the `resolvedType` stamp on the parameter, and the run binds the argument by it. A run handed no such stamp reads the written type as before.
