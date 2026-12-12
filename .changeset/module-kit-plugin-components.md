---
"@listen-fire/module-kit": minor
---

A module that offers functions can now be built as a WebAssembly component. Pass its `kind: 'plugin'` definition to `componentAdapter`, as an adapter's is passed, and build it with `lf-build-component`. listen-fire runs it; the Node loader (`loadComponentModule`) still loads adapters only, and now says so when it is given a module that offers functions.
