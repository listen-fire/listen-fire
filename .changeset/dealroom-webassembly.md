---
"@listen-fire/dealroom": patch
---

listen-fire now runs Dealroom inside itself as a WebAssembly module, so a project that connects `@lf/dealroom` no longer needs Node to run it. Your programs read and listen to Dealroom exactly as before, except that a failed request is now tried again a few times before the run fails (waiting as long as Dealroom's `Retry-After` asks, but never retrying the answer that means your API key has spent its allowance), and a refused API key names the `@lf/dealroom` credential to check.
