---
"@listen-fire/module-kit": patch
"@listen-fire/engine-contracts": patch
---
`BaseAdapter.resolveTypeRef` resolves a type id to itself, a display name one entry holds to that entry's id, and refuses a display name two entries hold by naming both ids (it took the last). The contract's comments on `recordType` and on the position constructors say the type id is the identity and the stamp.
