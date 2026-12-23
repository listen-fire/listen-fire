---
"@listen-fire/module-kit": patch
"@listen-fire/module-runtime": patch
"@listen-fire/engine": patch
"@listen-fire/embed": patch
---
A Node host's step call to a module carries what the run may still spend on the module's envelope (`budget`), for a component and for a process module, as listen-fire does: a model ask inside a step past the run's cap is refused at the door, and the run parks at its cap. `inStepCall` and `stepCallBudget` (`@listen-fire/module-runtime`, which the engine and the kit both depend on; the kit exports them too) set and read the figure. A plugin module's refused ask answers the engine the budget's refusal. The models lent over a models role refuse an ask whose prompt costs more than its budget leaves. Narrow break: `hostAdapter` takes the run's `ledger`, charges each call's cost to it and carries its budget; before, it dropped the cost.
