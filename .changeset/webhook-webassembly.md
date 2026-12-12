---
"@listen-fire/webhook": patch
---

listen-fire now runs the webhook module inside itself as a WebAssembly module, so a project that connects `@lf/webhook` no longer needs Node to run it. Your programs listen exactly as before. Unless your credential says none, a delivery is accepted only when its signature matches the one your credential names (Stripe's, or an HMAC-SHA256 in hex or base64 in the header you chose), and one that does not match, or has no signature, is refused with a 401.
