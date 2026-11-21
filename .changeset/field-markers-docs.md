---
"@listen-fire/engine-contracts": patch
---

The adapter protocol and the catalog's field type say what `required` (a write must give the field) and `mayBeAbsent` (a read may find it missing) mean, with an example each. A field a read may find missing needs `mayBeAbsent`, whatever `required` says.
