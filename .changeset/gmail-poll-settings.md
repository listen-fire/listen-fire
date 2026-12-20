---
"@listen-fire/gmail": minor
---

Two more numbers of the Gmail poll are settings, with today's number as the default: `poll_batch` (100 changes one poll delivers, the rest arriving on the next poll) and `resync_hours` (24 hours back a resync reaches when its checkpoint holds no last seen time). A value outside its range fails by the setting's name. Give them at connect with `--setting`.
