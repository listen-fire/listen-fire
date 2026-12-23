---
"@listen-fire/engine": patch
---
An adapter call whose module's model ask was refused past the budget the call carried (the module answered `budget_spent`, or the kit's `ModelBudgetSpentError` was thrown in process) is answered to the engine as `budget`, in listen-fire's words, with what the call spent, so the run meets its cap.
