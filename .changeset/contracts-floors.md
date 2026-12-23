---
"@listen-fire/embed": patch
"@listen-fire/module-kit": patch
"@listen-fire/module-runtime": patch
---
`@listen-fire/embed`, `@listen-fire/module-kit` and `@listen-fire/module-runtime` declare `@listen-fire/engine-contracts` `>=0.18.1 <1.0.0` (they admitted 0.16.6, 0.12.0 and 0.12.0). Each reads names first shipped in contracts 0.18.1: the models door's priced answer (`HostModelPricedAnswer`), the budget refusal's words and code (`BUDGET_SPENT_MESSAGE`, `BUDGET_SPENT_CODE`) and the step call budget's shape (`WireBudgetShape`). Beside earlier contracts the kit and embed loaded and failed at the first call that read one.
