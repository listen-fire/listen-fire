---
"@listen-fire/module-kit": patch
---
A module loaded in process is lent models that carry the step call's budget. `ModuleHost.models` may be a `ModelsFor` (as the kit's `hostModels` is), which is given each step's call its own models: each ask carries the figure the call was made with (`stepCallBudget`) less what the call's earlier asks cost, and an ask at zero or less is refused in listen-fire's words without asking the host, so a capped run parks at its cap as it does for a served module. A plain `ModuleModels` is lent as before, with no figure.
