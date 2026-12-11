---
"@listen-fire/movement-lang": minor
---

The record before a write (`company-[:@old]->`) holds one record or none, as an edge declared so does, from 0.17.0: `was = company-[:@old]->` is the record or absent, `company-[:@old]->?.Stage` reads its field, and `company-[:@old]->.Stage` is refused (`MOV_ABSENT_REQUIRED`). A walk off a write's or a match's handle is counted by its edges. A pick by position off one record (`was[0]`) is refused (`MOV_AT_RECORD_KEY`): it was always absent. See the 0.17 guide, section 19.
