---
"@listen-fire/dealroom": patch
---

A walk with a WHERE and a `LIMIT` stops at the limit only when Dealroom applied every test of the WHERE exactly (stage, status, type, gender and round with `==` or `IN`, the flags, `Launch Year` bounds, and the company terms a walk of `Funding Rounds` stamps). A test Dealroom matches by its hierarchy or loosely (`Industries`, `Locations`) now returns every loose match, and the engine keeps the first that pass. Before, `LIMIT 5` with such a test could answer fewer than five records while more matched.

The error for a read that passes 10,000 rows names the remedy that works: a WHERE in a form Dealroom applies (`==` or `IN` on `Growth Stage`).
