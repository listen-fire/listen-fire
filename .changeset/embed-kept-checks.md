---
"@listen-fire/embed": patch
---
A program run again on the same catalog is not checked again before it runs: each run after the first takes about a third less time on the package's benchmark. `checksKept` on the host's options says how many checks the host keeps (1000 by default). Needs the engine release that carries `RunMovementInput.keptChecks`.
