---
"@listen-fire/engine-contracts": minor
"@listen-fire/engine": minor
"@listen-fire/module-runtime": patch
"@listen-fire/module-kit": patch
"@listen-fire/embed": patch
---

A credential may be declared `jwtBearer` (adapter protocol 2.14, listen-fire 0.18.0): the manifest says, as data, which field holds the private key, the statement's claims, the token address and how its answer reads, and the host makes the token. The wire schema reads the declaration. The engine's remote host, module-kit's component host and `@listen-fire/embed` read the declaration under the same rules as listen-fire and refuse one that breaks them by name (`CREDENTIAL_DECLARATION_REFUSED`); each makes the token from the key, as listen-fire does, and hands the module the token and never the key.
