---
"@listen-fire/google-drive": patch
---

The module's kit block declares `grant` in `lf.kit.stateWrites`: a grant's whole effect is in the state the host keeps for the module, so `listen-fire modules test` judges it by that state and by no write reaching Google, where before it failed every pass with `the run says it wrote, but no write reached the vendor`.
