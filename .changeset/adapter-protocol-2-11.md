---
"@listen-fire/engine-contracts": patch
"@listen-fire/engine": patch
---

`PROTOCOL_MINOR` is 11, adapter protocol 2.11, which names the two kinds of failed write. `listen-fire` records which kind a failed write was; the Node engine reads either code as a failed write. A host refusing a newer module now says it speaks 2.0–2.11.
