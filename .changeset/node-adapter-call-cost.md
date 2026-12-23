---
"@listen-fire/engine": patch
"@listen-fire/embed": patch
---
What an adapter call spent rides the call's own answer (`adapters.call`'s `cost`), failed call or not, as listen-fire's host answers it, so the run is charged as the answer arrives rather than when the segment closes. `@listen-fire/embed` charges what a module loaded in process charges to `ctx.spend` (a model ask's cost, as the kit charges it) to the run whose step made the call; before, it was dropped.
