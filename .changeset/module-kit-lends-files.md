---
"@listen-fire/module-kit": patch
---
A component that declares `files` loads in a Node host that passes a file store (`fileStore`, with `fileLimits` to change any limit): the kit lends it `call-files` over the store, with the tool's limits as defaults and its texts. The store has three functions, `store`, `read` and `remove`; the kit removes a file whose put did not end whole: one it refused after the store answered, and one the store answers after its call ended. `AdapterModuleDefinition.movesFiles` says a definition needs the store. A component that imports `call-files` no longer counts as keeping state unless its package declares `state` too.
