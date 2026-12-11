---
"@listen-fire/evertrace": patch
---

A walk with a WHERE and a `LIMIT` stops at the limit only when Evertrace applied every test of the WHERE exactly (a `Score` lower bound from 1 to 10, or `Saved Search ==` on its own). A test Evertrace matches loosely (`Name ==` is a partial match, a date is sent as a whole day) now returns every loose match, and the engine keeps the first that pass. Before, `LIMIT 5` with such a test could answer fewer than five records while more matched.
