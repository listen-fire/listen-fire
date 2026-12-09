---
"@listen-fire/module-kit": patch
"@listen-fire/github": patch
"@listen-fire/attio": patch
"@listen-fire/airtable": patch
---

**Behaviour changed (patch, by the owner's decision):** `retryingFetch` no longer sends a write again after a server error or a lost connection by default. This holds for every write: creates, updates and deletes. It resends a write only when the vendor answered "slow down" (429), when the connection was never made, or when the request carries the module's declared repeat header. Otherwise it stops with `WriteMayHaveAppliedError`, which keeps the vendor's answer in its message and its status as a field. A passing 503 on a write used to be sent again; it now fails the run, saying the write may have been applied. Why: resending a write after a server error could apply it twice. A module that passes its own `mayRetry` is unchanged.

A write whose retries are spent says "not applied" only if no attempt could have reached the vendor.

- GitHub: the same resend decisions as before. The error's code and text change.
- Attio: a server error or a lost connection stops a write at once. Queries sent as POST are still sent again. A create or update that fails after its first request was applied says the write may have been applied.
- Airtable: as Attio. Its write errors name Airtable again.
