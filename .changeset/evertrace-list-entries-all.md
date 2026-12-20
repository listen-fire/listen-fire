---
"@listen-fire/evertrace": patch
---

A listen on `List Entries` no longer loses entries when a list gets more than 2,000 new ones between two looks. Before, it read the 2,000 newest, moved its mark past them, and the older new entries never arrived. Now each look reads as far as the new setting `list_pages` allows (20 pages of 100 entries by default) and the next look carries on from where it stopped, so every new entry arrives once. A look that fails part way keeps the mark where it was.
