---
"@listen-fire/module-kit": patch
"@listen-fire/embed": patch
"@listen-fire/engine-contracts": patch
---
A component that declares `models` is lent the embedder's `moduleHost.models` (`loadComponent`, `loadComponentBytes`, `loadInstalledModules(folder, { moduleHost })`), told which module asks, and refused at load by name without it. Each answer's cost rides the call's own answer. An ask whose budget is spent is refused in listen-fire's words without asking, and the embedder's models may answer that refusal themselves. `HostModels` and `ModuleHostLending` are exported from `@listen-fire/embed`; `BUDGET_SPENT_MESSAGE` and `HostModelPricedAnswerShape` from `@listen-fire/engine-contracts`.
