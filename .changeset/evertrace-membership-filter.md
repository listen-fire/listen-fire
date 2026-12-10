---
"@listen-fire/evertrace": patch
---

`"YC Alumni" IN s.Tags` (a literal tested against a list field) is sent to Evertrace as the same filter `s.Tags == "YC Alumni"` sent, instead of fetching every signal and filtering them in the engine.

A list entry whose signal or list Evertrace no longer has answers none along `Signal` or `List`, so the run fails with the engine's message naming the edge, which declares exactly one. Before, the 404 failed the run as a connection error that hid the cause. Any other failure still fails the run as before.
