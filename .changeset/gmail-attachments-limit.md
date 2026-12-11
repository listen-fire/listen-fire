---
'@listen-fire/gmail': patch
---

A walk of a message's attachments with a `WHERE` and a `LIMIT` no longer cuts to the limit before the test. `m-[a:Attachments WHERE a.Name == "b.pdf" LIMIT 1]->` now finds `b.pdf` when `a.pdf` comes first.
