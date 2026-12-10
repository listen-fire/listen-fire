---
'@listen-fire/movement-lang': minor
'@listen-fire/engine': minor
'@listen-fire/engine-contracts': minor
---

0.17.0, a new compatibility key: every built in function is named for the type it works on (`Number.sum`, `Date.earliest`, `Number.toText`, and the old names refused with their rewrites), `ai(…)` is removed, an edge says how many records it holds (the engine fails a run where a module answers otherwise), a read over many is a list for none and for one record, a list is refused where one value is taken and in text and as a condition or a fallback, a call after a dot is refused, a name called `fire` or by another statement word is refused, `CONTAINS` is retired for `List.includes` and `Text.includes`, `first` and `last` over a walk in no order are refused, `...` of one value is refused, and the `fire` statement is added. A pin of `0.16.x` is refused by name ("validate it under 0.17.0 and upgrade it"). The catalog gains the optional `holds` on an edge and `fieldFunctions` on a writable root, and a module's reference gains `neverEmpty`. The wasm artifacts are rebuilt. The guide is `docs/language/migrating-to-0.17.md`.
