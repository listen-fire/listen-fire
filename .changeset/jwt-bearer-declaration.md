---
"@listen-fire/engine-contracts": minor
"@listen-fire/engine": minor
"@listen-fire/module-runtime": patch
"@listen-fire/module-kit": patch
---

A credential may be declared `jwtBearer` (adapter protocol 2.14, listen-fire 0.18.0): the manifest says, as data, which field holds the private key, the statement's claims, the token address and how its answer reads, and the host makes the token. The wire schema reads the declaration. The engine's remote host and module-kit's component host refuse a `jwtBearer` declaration by name when they read the manifest, until they make the token themselves; `@listen-fire/embed` still hands an in-process JavaScript module every field of such a credential, the key included.
