---
"@listen-fire/engine": minor
"@listen-fire/engine-contracts": minor
"@listen-fire/movement-lang": minor
---

A `resolveEntity` candidate may carry `exact` (adapter protocol 2.13, listen-fire 0.18.0). `true` says the module's own rule found this record, and `unique by (FUZZY …)` takes it without asking the judge when it is the only exact candidate, even beside near ones; `false` says it is never taken without the judge; a candidate with none is compared on the written fields as before. Two exact candidates go to the judge. A value that is not `true` or `false` fails the write by name. A module states no minor for it: an older host ignores the member and asks the judge.
