---
'@listen-fire/gmail': patch
---

A walk that orders a text field (`m.Subject > "M"`, and `>=`, `<`, `<=` on `Subject`, `From` and `Labels`) no longer sends Gmail a word search for it. The search for the word M missed every subject after M that does not hold the word; the engine now applies the test to every message the rest of the WHERE finds.
