---
"@listen-fire/attio": minor
---

A write that searches Attio for a record to change handed the engine's judge the first 10 matches and said nothing about the rest, so a record past the 10th could be missed and a second one made. It now reads one more than the judge takes, in pages of at most 500, and, when more than that fit, fails naming the new setting `judge_candidates` (default 10, at most 1,000) and writes nothing. Reading the attributes of an object stopped after 10,000 with a line in the module's own log; it now fails naming the object, the pages read and the new setting `attribute_pages` (default 20 pages of 500). Give a setting at connect with `--setting`. Three client methods nothing called, which cut their reads at 5, are deleted.

### Breaking

- A write whose search finds more than 10 records that fit its `unique by` fields used to go on with the first 10 and now fails. Name a narrower `unique by`, or raise `judge_candidates`.
- An object with more than 10,000 attributes now fails to read where it used to be read short. Raise `attribute_pages`.
