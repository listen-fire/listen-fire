---
"@listen-fire/engine-contracts": minor
"@listen-fire/engine": minor
"@listen-fire/module-runtime": patch
---

A credential may be declared `jwtBearer` (adapter protocol 2.14, listen-fire 0.18.0): the manifest says, as data, which field holds the private key, the statement's claims, the token address and how its answer reads, and the host makes the token. The wire schema reads the declaration; the Node host refuses a `jwtBearer` credential by name until it makes the token itself, and never sends its key field to the module.
