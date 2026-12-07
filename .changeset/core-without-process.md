---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

The engine's logger reads no `process` where there is none: a module built as a WebAssembly component loads it, and its host takes the lines. The core needs Node 24.20 or later (`>=24.20.0 <25`): `url_parse` answers as Node 24's URL parser does, a break this patch makes by the owner's decision (the CHANGELOG). This release carries `@listen-fire/module-runtime`'s patch (`Queue` without Node's `EventEmitter`).
