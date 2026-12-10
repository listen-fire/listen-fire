---
"@listen-fire/gmail": patch
---

`"INBOX" IN m.Labels` (a literal tested against a list field) is sent to Gmail as the same search `m.Labels == "INBOX"` sent, instead of reading the whole mailbox and filtering in the engine.

The catalog names `List.includes(m.Labels, "INBOX")` where it named the retired `CONTAINS`.
