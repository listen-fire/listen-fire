---
"@listen-fire/stripe": patch
---

listen-fire now runs Stripe inside itself as a WebAssembly module, so a project that connects `@lf/stripe` no longer needs Node to run it. Your programs read and listen to Stripe exactly as before, and a webhook is still accepted only when it carries a valid signature from Stripe: one with a wrong, stale or missing signature is refused with a 401.
