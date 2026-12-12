---
"@listen-fire/evertrace": patch
---

listen-fire now runs Evertrace inside itself as a WebAssembly module, so a project that connects `@lf/evertrace` no longer needs Node to run it. Your programs read, write and listen to Evertrace as before, with these changes:

- A read that fails with a server error, a lost connection or "too many requests" is now asked again, up to four tries in all. A write is asked again only when Evertrace refused it as too many requests or the connection was never made; any other failure of a write stops it and says it may have been applied.
- After "too many requests", the wait is the number of seconds Evertrace states, in the `Retry-After` header or in the answer's `retryAfter`, and 2 seconds when it states none.
- All the waiting on one request adds up to at most 60 seconds. If Evertrace asks for a wait that does not fit in what is left, the call now fails at once instead of waiting.
- A refused API key now names the `@lf/evertrace` credential to check.
