---
"@listen-fire/embed": patch
---
`@listen-fire/embed` declares the least `@listen-fire/engine` it runs beside: `>=0.18.1 <1.0.0` (it was `>=0.14.2`). The role modules call engine functions first shipped in 0.18.1 (`reportRunCostLine`, `remainingRunBudget`, `runIdOfSegment`, `parseJsonReply`) and read `SlotRefused.reason`, so beside an earlier engine the package loaded and then failed at the first role call with `… is not a function`.
