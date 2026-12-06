---
"@listen-fire/airtable": minor
---

Airtable ships as a WebAssembly component too: the package carries `dist/airtable.wasm` and declares it, with the one host it reaches, in its `lf` block (`component`, `reaches: ["api.airtable.com"]`). `listen-fire connect` installs it as that component, and an embedder's Node loads the same file. It needs this release of `@listen-fire/module-kit`, whose `adapter_protocol` it imports. Accepts Node 24.
