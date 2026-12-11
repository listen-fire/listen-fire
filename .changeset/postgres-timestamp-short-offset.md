---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

A timestamp as Postgres prints it, `2026-03-12 10:00:30+01` (an offset of hours alone), is read as the instant it names, the same as `2026-03-12T10:00:30+01:00`. It was read as its date and nothing else, so `DateTime.parse` answered midnight and a sort, a total or a comparison found no instant in it.
