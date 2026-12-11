---
"@listen-fire/granola": patch
---

A walk with a WHERE and a `LIMIT` no longer stops at the limit before the engine has tested the records. Granola applies no test of a walk's WHERE itself, so it now takes the `LIMIT` only when the walk has no WHERE; with one it returns every note and the engine keeps the first that pass. Before, `LIMIT 5` with a WHERE could answer fewer than five notes while more matched.

A walk with a `LIMIT` also skipped empty notes after cutting to the limit, so it could answer fewer than asked. It now skips them first.
