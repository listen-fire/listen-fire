---
"@listen-fire/granola": patch
---

listen-fire now runs Granola inside itself as a WebAssembly module, so a project that connects `@lf/granola` no longer needs Node to run it. Your programs read and listen to Granola as before, with these changes:

- A request that fails with a server error, a lost connection or "too many requests" is now asked again, up to four tries in all.
- A "too many requests" answer no longer waits without limit. The wait is the number of seconds Granola states in `Retry-After`, and all the waiting on one request adds up to at most 20 seconds. If Granola asks for a wait that does not fit in what is left, the call now fails at once.
- A refused API key now names the `@lf/granola` credential to check.
