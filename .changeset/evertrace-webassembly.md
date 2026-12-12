---
"@listen-fire/evertrace": patch
---

listen-fire now runs Evertrace inside itself as a WebAssembly module, so a project that connects `@lf/evertrace` no longer needs Node to run it. Your programs read, write and listen to Evertrace exactly as before, except that a failed request is now tried again a few times before the run fails (a write only when Evertrace refused it as too many requests), a rate limit is waited out by the `Retry-After` header and no longer by the number in the answer's body, and a refused API key names the `@lf/evertrace` credential to check.
