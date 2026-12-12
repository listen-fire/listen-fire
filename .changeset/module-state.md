---
"@listen-fire/module-kit": minor
---

A module built as a WebAssembly component can keep state: a module that declares `"lf": { "capabilities": ["state"] }` in its `package.json` is built against a world that lends each call a handle, and `componentScopedAdapter(definition, options)` (exported as `scopedAdapter` from `component.ts`) makes `ctx.kv` that handle's state, with `get`, `set`, `delete`, `list` and `compareAndSet`. A module that declares nothing is built and runs as before. The kit's own Node loader and `serve-module` cannot run it yet. The kit's test command seeds state from the test file: `lf.kit.state` gives keys and JSON values, written in sorted order before the programs run. Values are stored as given, not encrypted, so keep tokens in the credential. `docs/writing-a-module.md` has a section on it.
