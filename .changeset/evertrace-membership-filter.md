---
"@listen-fire/evertrace": patch
---

`"YC Alumni" IN s.Tags` (a literal tested against a list field) is sent to Evertrace as the same filter `s.Tags == "YC Alumni"` sent, instead of fetching every signal and filtering them in the engine.
