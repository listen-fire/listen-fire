---
"@listen-fire/module-kit": patch
"@listen-fire/engine-contracts": patch
---
The kit's name resolver (`BaseAdapter.resolveTypeRef`, and the resolver a module reaches through `this.resolver`) answers a type id with itself and a display name one entry holds with that entry, for the type, a field, an edge and a collection. A display name two entries hold, such as `Deals` shown by `tblA` and `tblB`, is refused naming both ids, in the `try…` variants too (it took the last). The contract's comments say `recordType` is the type id and that a tool before 0.18.2 or a module not yet released again still sends the display name.
