---
"@listen-fire/module-kit": patch
"@listen-fire/engine-contracts": patch
---
A call made for a step of a run carries the run's `budget`. The kit puts it, less what the call's earlier asks cost, on each model ask. An ask the host refuses throws `ModelBudgetSpentError`, and a call that lets it escape answers `budget_spent` (a write that sent its vendor a request first answers `write_may_have_applied`).
