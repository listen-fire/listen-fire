---
"@listen-fire/movement-lang": patch
"@listen-fire/engine": patch
"@listen-fire/engine-contracts": patch
---

A program may handle a write a system refused: `write deal { Stage: "Closed" } else (why) { … }` runs the block instead of failing the run, when the module refused with a kind its record type declares. A module declares each record type's refusals (`refusals` on its descriptor), and the catalog snapshot gains an optional `refusals`, which a 0.17.0 reader refuses. A host copies the module's code into `detail.code` and its refusal into `detail.refusal`; the TypeScript host does that in process and over the wire, and reads `refusedBy` on the engine's failure `MOVENG_WRITE_REFUSAL_UNDECLARED` (a handler is written and the module refused with a kind its type never declared), which `MovementEngineErrorCode` now lists and whose `cause` is the refused call's error. A handled refusal is a `write` trace entry with `outcome: 'failed'` and the optional `refused` kind, at every recording option. Also in this release: a field compared with a written text narrows a value that is one of several records (`if (r.Kind == "Hold") { r.Rule }`), and a comparison that can never be true is refused (`MOV_ENUM_UNKNOWN_VALUE`).

The parsed program gains `refused` on a write (a `RefusalHandler`: the bound `name`, its `nameSpan` and the handler's `body`), and the catalog types gain `refusals` (a `RefusalSchema` per kind: `kind`, `description`, `fields`). A field read off a parenthesised value is the `field` expression the parsed program already had, so it adds no member. The description's legend gains a clause, `refuses K { fields } a write of the record may be refused as K`, which changes the first line of every authoring digest.
