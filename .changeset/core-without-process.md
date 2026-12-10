---
"@listen-fire/movement-lang": minor
"@listen-fire/engine": minor
"@listen-fire/engine-contracts": minor
---

The engine's logger reads no `process` where there is none: a module built as a WebAssembly component loads it, and its host takes the lines. The core needs Node 24.20 or later (`>=24.20.0 <25`), a break this release makes, with the new key (the CHANGELOG): the toolchain and its tests run on Node 24 only. This release carries `@listen-fire/module-runtime`'s patch (`Queue` without Node's `EventEmitter`).
