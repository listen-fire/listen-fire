---
"@listen-fire/webhook": patch
---

`listen-fire modules test` now runs this module: it declares a fake sender, a delivery it takes and one it must refuse (a bad signature). The manifest now states `introspectedSchema`, which says the module's types need a connection's credential to describe, so `listen-fire modules show` no longer tries to describe it alone. Nothing the module does at run time changes.
