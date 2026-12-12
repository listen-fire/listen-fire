---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

listen-fire runs a module that offers functions as a WebAssembly component, including one added from a registry: `check` knows its functions and `run` calls them, as when the module runs in Node. Before, such a module added from a registry was taken for one with records, and `credential add` told you to connect it.

`listen-fire modules test` now tests a module that offers functions: it runs the programs in the module's `kit-calls` folder (`lf.kit.calls`), fails when a function is called by none of them, and runs the passes that break the service's answers. A module that calls no service may leave `fake` and `credential` out of `lf.kit`; those passes are then reported as not applicable. A module with records and no `lf.kit.fake` is refused in the same words as before.

A pass that broke nothing no longer says `pass`, for any module. When the programs sent no request of the kind the pass breaks (a module that only reads has no write to break), the pass says `not applicable` and why, for example `not applicable: no write was sent`, and counts as neither a pass nor a failure. For a module with records whose write programs send writes, the output is unchanged, except that a pass which troubled no request is reported `not applicable` where it said `pass`, for a whole pass or for one program inside a pass.
