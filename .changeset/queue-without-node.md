---
"@listen-fire/module-runtime": patch
---

`Queue` keeps its events (`enqueue`, `complete`, `error`, `empty`) through an emitter of its own rather than Node's `EventEmitter`, so a module built as a WebAssembly component can use it. An `error` with no listener is no longer thrown. Accepts Node 24.
