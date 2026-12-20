---
"@listen-fire/module-runtime": minor
"@listen-fire/embed": minor
---

`LF_TOKEN_CALL_TIMEOUT_MS` (or `tokenSettings`) now takes any positive value in a Node host. It stopped the start by name at 25000 or more, because the secrets module client (`SecretsSlotBackend`) holds a lock lease of a fixed 30 seconds. The client now takes `{ leaseMs }`, and `SecretsSlotBackend.leaseFor(callTimeoutMs)` gives one a token call of that time limit ends well inside. An embedder that keeps secrets in a secrets module and sets a time limit of 25000 or more passes it.
