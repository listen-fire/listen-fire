---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
"@listen-fire/module-kit": patch
"@listen-fire/airtable": patch
"@listen-fire/slack": patch
---

A record comes with the fields the program reads. The request for a step's records (`getRelated`, `iterateRelatedPage`) may carry `fields`, and each record answered may carry their values in `fields`; the engine reads a value that came with a record and calls `getFieldValue` only for one that did not. The kit's `relatedWithFields` builds such a record. Airtable sends every named field; Slack sends the fields it holds and leaves out the three that ask Slack. Within adapter protocol version 2, additive: a module that ignores the member works as before.
