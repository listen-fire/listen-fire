---
"@listen-fire/engine-contracts": patch
---

The lock contract's shared cases ship as `conformance/module-lock.json`: what a reader of `lf.lock` and `lf-modules/` decides, case by case, which every host that reads them runs. A host in Node reads them with `require('@listen-fire/engine-contracts/conformance/module-lock.json')`. Any other host finds the file at `dist/conformance/module-lock.json` in the package.
