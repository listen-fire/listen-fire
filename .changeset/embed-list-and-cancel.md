---
"@listen-fire/embed": patch
---
The host lists a program's runs that have not finished (`unfinishedRuns`) and cancels a run by its id (`cancel`): a waiting run is ended in the store, as `listen-fire cancel` ends one, and a run in a step stops at its next check. `limits.cancelCheckEvery` sets how many statements a step makes between two checks. A store of the embedder's own needs `runs.list`, `runs.requestCancel` and `runs.cancelRequested` for the two entries; without them, they fail naming the method. Needs the engine release that carries `RunMovementInput.cancelCheckEvery`.
