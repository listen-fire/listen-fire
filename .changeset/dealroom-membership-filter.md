---
"@listen-fire/dealroom": patch
---

`"fintech" IN c.Industries` (a literal tested against a list field) is sent to Dealroom as the same search `c.Industries == "fintech"` sent, instead of fetching every company and filtering them in the engine.

The catalog and the errors name `List.includes(c.Industries, "fintech")` where they named the retired `CONTAINS`.
