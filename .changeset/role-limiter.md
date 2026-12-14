---
"@listen-fire/engine-contracts": minor
"@listen-fire/module-kit": minor
---

A module that fills the limiter role may open connections. A module's manifest setting may declare `address: { defaultPort }`, which marks a setting whose value is a URL the module may connect to (`WireModuleSetting`). The kit's `module.wit` gains the `net` interface (`connect`, and a `connection` resource with `write`, `read` and `start-tls`), the `limiter` interface (`handle`) and the `limiter-component` world, which a Rust limiter module builds against. A package declares the capability with `"capabilities": ["connect"]` and the role with `"role": "limiter"`. The kit does not build a limiter from TypeScript.
