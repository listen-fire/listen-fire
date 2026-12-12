---
"@listen-fire/module-kit": minor
---

The module kit hashes without Node's `crypto`, so the code in a module that checks an inbound request's signature can run inside a WebAssembly module. New in `@listen-fire/module-kit/hashing`: `sha256`, `hmacSha256`, `sameBytes` (false for different lengths, reads every byte when they are equal), `utf8`, `toHex`, `fromHex`, `toBase64` and `fromBase64`. `verifyStripeSignature`, `hmacSha256Hex` and `sameText` use them and answer as before, for every input. `verifyStripeSignature` now also takes a request whose bytes are a `Uint8Array`. SHA-256 and HMAC are from `@noble/hashes` 1.8.0, which the kit now depends on. `verifyStripeSignature` now refuses an empty or blank secret, where it accepted a signature made with an empty key.
