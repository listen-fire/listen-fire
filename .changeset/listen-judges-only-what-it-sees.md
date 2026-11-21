---
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
"@listen-fire/movement-lang": patch
---

The listen judge no longer fires a listen whose earlier hop is filtered by a WHERE the arrival does not carry the record for (a hop its plan marks `resolved` that `carries` does not name). Only the host can judge that hop, by listing its members and keeping the arrivals under those that match. An arrival is now judged on such a plan only when its host says it did that (`scoped: true` on the judge's arrival; `listenFires` takes it as `delivery.scoped`). Without it, the verdict is `{ undecided }` where it was `{ fires: true }` for every member alike. listen-fire scopes arrivals itself and is unchanged; the embed kit already refuses such a listen at save.
