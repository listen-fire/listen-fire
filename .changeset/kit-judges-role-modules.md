---
"@listen-fire/module-kit": patch
---

A module that fills a role is tested with `listen-fire modules test <folder>`, which calls the role's methods against a fake of its vendor and ends `no failures.` when the module passes. The author adds an `lf.kit` block to the module's `package.json` and a small fake server. The guide "Writing a module" has the block and what each role's fake must do.
