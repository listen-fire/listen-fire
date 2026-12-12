---
"@listen-fire/dealroom": patch
---

listen-fire now runs Dealroom inside itself as a WebAssembly module, so a project that connects `@lf/dealroom` no longer needs Node to run it. Your programs read and listen to Dealroom as before, with these changes:

- A request that fails with a server error or a lost connection is tried up to four times before the run fails. It was tried once.
- After a "slow down" answer the module waits what Dealroom's `Retry-After` asks, and at least one second. A call fails at once when the waits would pass 90 seconds in all. Each wait used to be cut to 30 seconds.
- The answer that means your API key has spent its allowance is still not tried again.
- A call that fails after its retries reports the module kit's retry error, where it reported Dealroom's own.
- A refused API key names the `@lf/dealroom` credential to check.
