---
"@listen-fire/module-kit": patch
"@listen-fire/github": patch
"@listen-fire/attio": patch
---

**Behaviour changed (patch, by the owner's decision):** `retryingFetch` no longer sends a write again after a server error or a lost connection by default. It resends a write only when the vendor refused it (429) or never received it, or the request carries the module's declared repeat header; otherwise it stops with `WriteMayHaveAppliedError`. Why: resending a create after a server error could create it twice. A module that passes its own `mayRetry` is unchanged.
