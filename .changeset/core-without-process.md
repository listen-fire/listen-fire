---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

The engine's logger reads no `process` where there is none: a module built as a WebAssembly component loads it, and its host takes the lines. The core accepts Node 24 (`>=22.23.4 <25`). This release carries `@listen-fire/module-runtime`'s patch (`Queue` without Node's `EventEmitter`).
