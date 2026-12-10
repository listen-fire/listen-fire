---
"@listen-fire/gmail": patch
---

`"INBOX" IN m.Labels` (a literal tested against a list field) is sent to Gmail as the same search `m.Labels == "INBOX"` sent, instead of reading the whole mailbox and filtering in the engine.

The catalog names `List.includes(m.Labels, "INBOX")` where it named the retired `CONTAINS`.

`To` and `Cc` reach Gmail as a `to:` or `cc:` search only for membership (`List.includes(m.To, "rita@acme.com")`, or an older core's `"rita@acme.com" IN m.To`), and a recipient written with its name (`"Rita" <rita@acme.com>`) is searched by its address. `==`, a field `IN` a list, and a value with no address are left to the engine. Before, every op sent the same term, and a recipient with its name became a search Gmail could not read, which could leave out mail the WHERE holds of. Both fields now declare only `contains`.
