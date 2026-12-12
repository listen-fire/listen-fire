---
"@listen-fire/granola": patch
---

listen-fire now runs Granola inside itself as a WebAssembly module, so a project that connects `@lf/granola` no longer needs Node to run it. Your programs read and listen to Granola exactly as before, except that a failed or rate limited request is now tried again a few times before the run fails, and a refused API key names the `@lf/granola` credential to check.
