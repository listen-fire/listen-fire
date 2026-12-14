---
"@listen-fire/module-kit": minor
"@listen-fire/embed": minor
"@listen-fire/engine-contracts": patch
---

A Node program runs a WebAssembly module that keeps state. `@listen-fire/module-kit` lends each call a handle to the state of the credential the call carries, with the same limits and refusal texts as `listen-fire`. A host built on the kit gives `loadComponentModule` and `loadComponentBytes` `declared: { package, capabilities }`, runs each call inside `inCallOrigin(...)`, and supplies a store with the five calls `get`, `set`, `delete`, `entries` and `compareAndSet`, each naming the tenant. `limitedModuleState(store)` wraps it with the limits, and its `deleteState` and `deleteModuleState` delete one credential's state or every state kept for a module. `memoryModuleState()` is a store to test with. When a store call throws, the module is answered `the module state store failed` and the error goes to the log given at load.

`@listen-fire/embed` supplies all of it. `createEmbeddedHost({ moduleState })` takes the store, and keeps state in memory without one. Every `connect` with a credential gives the connection a state id, the field `lf_state_id` of the stored credential. Connecting a static credential again over a live connection of the same module keeps its id and values. Any other `connect`, including every OAuth sign in, makes a new id and deletes the old values; `disconnect` deletes them too. When deleting fails, the error names the module and the old state id, and the new connection stands. A connection made by an earlier release gets its id the first time a module that keeps state is loaded on it, with no reconnect. A vault shared by several processes needs a `writeBack` that honours the record's version. `connect` refuses a credential that names `lf_state_id`, in any letter case. `moduleHost` can no longer supply a state store. Values are not encrypted, so keep tokens in the credential.

Every component a Node host runs now has a time limit of 300 seconds on one call, set with `callDeadlineMs` when loading it. Before, there was none. A call that runs past it fails with `module "{name}" did not answer "{method}" within {seconds}s`.

The lock reader in `@listen-fire/embed` refuses a component manifest whose `capabilities` is not a list of `state` or `connect`, as `listen-fire` does. `@listen-fire/engine-contracts` adds the shared lock cases that carry them.
