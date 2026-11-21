---
"@listen-fire/engine": patch
"@listen-fire/movement-lang": patch
---

A listen can fire a function the listening file imports (`import { frog } from "lib/frog"`, then `listen to … fire frog`). Such a listen checked clean, but every run of it failed `MOVENG_NOT_FOUND`. The engine now runs the function its import binds, in its library's scope, an aliased import (`{ frog as f }`, fired as `f`) by its local name. The check stamps the waits off the function's parameter in its library, and `triggerAwaitsOf` reads them there when it is handed the check's `link` (a new optional input).
