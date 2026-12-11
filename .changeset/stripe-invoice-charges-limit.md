---
'@listen-fire/stripe': patch
---

An invoice's `Charges` with a `WHERE` and a `LIMIT` no longer cuts to the limit before the test. `inv-[c:Charges WHERE c.Created < T LIMIT 2]->` answered the newest two attempts and then dropped them; it now answers the newest two before `T`.
