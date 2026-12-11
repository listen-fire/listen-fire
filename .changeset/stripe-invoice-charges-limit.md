---
'@listen-fire/stripe': patch
---

An invoice's `Charges` cut to a `LIMIT` only when the walk carries no `WHERE`. No answer changes today: the engine never sends this edge a `LIMIT` beside a `WHERE`, since Stripe filters it in the module. Before, a `LIMIT` that did arrive with a `WHERE` would have cut to the newest attempts before the engine's test.
