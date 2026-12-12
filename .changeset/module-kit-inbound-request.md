---
"@listen-fire/module-kit": minor
"@listen-fire/webhook": patch
---

A module that checks its own inbound requests can run as a WebAssembly module: `inboundRequest(input).bytes` is now a `Uint8Array` where it was a `Buffer`, and the request is read with no Node type. A `Buffer` method on `request.bytes` (`toString('hex')`, `equals`) no longer type checks: wrap it with `Buffer.from(request.bytes)`, or use the kit's `toHex` and `sameBytes`. The kit reads a body the same bytes as Node 24 does for the tested texts, including those with characters above U+00FF and lone surrogates. The webhook module takes the bytes as a `Uint8Array`.
