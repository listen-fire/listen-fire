---
"@listen-fire/handbook": patch
---

The handbook says a test proves the whole path (`x?.F != null` proves `x.F`; `c.Previous.Score != null` proves that path) and that a call to the right of a test is checked under it. Its own guard now checks these constructs, against a catalog with a record held in a field.
