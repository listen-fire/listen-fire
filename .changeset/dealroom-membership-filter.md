---
"@listen-fire/dealroom": patch
---

`"fintech" IN c.Industries` (a literal tested against a list field) is sent to Dealroom as the same search `c.Industries == "fintech"` sent, instead of fetching every company and filtering them in the engine.

The catalog and the errors name `List.includes(c.Industries, "fintech")` where they named the retired `CONTAINS`.

A walk of `Funding Rounds` written by an older core as `` "Europe" IN r.`Company Locations` `` (or the same on `Company Industries`, alone or in an OR) now stamps the terms Dealroom matched on each round, as `` List.includes(r.`Company Locations`, "Europe") `` does. Before, the engine's check of the WHERE dropped every round Dealroom matched by its hierarchy (a company in Berlin for "Europe").
